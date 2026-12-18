//! This module provides functionality for showing [`Snarl`] graph in [`Ui`].

use std::{collections::HashMap, sync::Arc};

use egui::{
    Align, Color32, CornerRadius, Frame, Id, IdSalt, Key, Layout, Margin, Modifiers, PointerButton,
    Pos2, Rect, Scene, Sense, Shape, Stroke, StrokeKind, Style, Ui, UiBuilder, UiKind, UiStackInfo,
    Vec2,
    collapsing_header::paint_default_icon,
    emath::{GuiRounding, TSTransform},
    epaint::Shadow,
    pos2,
    response::Flags,
    vec2,
};
use egui_scale::EguiScale;
use smallvec::SmallVec;

use crate::{InPin, InPinId, Node, NodeId, OutPin, OutPinId, Snarl, ui::wire::WireId};
type WireEnd = (WireId, Pos2, Pos2, Color32, WireStyle);

mod anatomy;
mod background_pattern;
mod cable;
mod nesting;
mod pin;
mod scale;
mod state;
mod viewer;
mod wire;

use self::{
    nesting::ViewHost,
    state::{NewWires, NodeState, RowHeights, SnarlState, has_keyboard, take_keyboard},
    wire::{adjust_frame_size, cached_default_route, pick_wire_style},
};

pub use self::{
    anatomy::{
        InsertionAnchor, MeasuredNode, MeasuredPin, MeasuredWire, SnarlAnatomy, SnarlTransform,
        SnarlViewIds, WireAction, WireTrigger, WireView, get_snarl_anatomy,
    },
    background_pattern::{BackgroundPattern, Grid},
    cable::{CableAnchor, CableGeometry, CableHit, CableSway},
    pin::{AnyPin, AnyPins, PinInfo, PinShape, PinWireInfo, SnarlPin},
    state::{get_selected_nodes, get_selected_wire, set_selected_wire, update_selected_nodes},
    viewer::SnarlViewer,
    wire::{WireBead, WireLayer, WirePaint, WirePins, WireRoute, WireStyle},
};

/// Controls how header, pins, body and footer are placed in the node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "egui-probe", derive(egui_probe::EguiProbe))]
pub enum NodeLayoutKind {
    /// Input pins, body and output pins are placed horizontally.
    /// With header on top and footer on bottom.
    ///
    /// +---------------------+
    /// |       Header        |
    /// +----+-----------+----+
    /// | In |           | Out|
    /// | In |   Body    | Out|
    /// | In |           | Out|
    /// | In |           |    |
    /// +----+-----------+----+
    /// |       Footer        |
    /// +---------------------+
    ///
    #[default]
    Coil,

    /// All elements are placed in vertical stack.
    /// Header is on top, then input pins, body, output pins and footer.
    ///
    /// +---------------------+
    /// |       Header        |
    /// +---------------------+
    /// | In                  |
    /// | In                  |
    /// | In                  |
    /// | In                  |
    /// +---------------------+
    /// |       Body          |
    /// +---------------------+
    /// |                 Out |
    /// |                 Out |
    /// |                 Out |
    /// +---------------------+
    /// |       Footer        |
    /// +---------------------+
    Sandwich,

    /// All elements are placed in vertical stack.
    /// Header is on top, then output pins, body, input pins and footer.
    ///
    /// +---------------------+
    /// |       Header        |
    /// +---------------------+
    /// |                 Out |
    /// |                 Out |
    /// |                 Out |
    /// +---------------------+
    /// |       Body          |
    /// +---------------------+
    /// | In                  |
    /// | In                  |
    /// | In                  |
    /// | In                  |
    /// +---------------------+
    /// |       Footer        |
    /// +---------------------+
    FlippedSandwich,
    // TODO: Add vertical layouts.
}

/// Controls how node elements are laid out.
///
///
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "egui-probe", derive(egui_probe::EguiProbe))]
pub struct NodeLayout {
    /// Controls method of laying out node elements.
    pub kind: NodeLayoutKind,

    /// Controls minimal height of pin rows.
    pub min_pin_row_height: f32,

    /// Controls how pin rows heights are set.
    /// If true, all pin rows will have the same height, matching the largest content.
    /// False by default.
    pub equal_pin_row_heights: bool,
}

impl NodeLayout {
    /// Creates new [`NodeLayout`] with `Coil` kind and flexible pin heights.
    #[must_use]
    #[inline]
    pub const fn coil() -> Self {
        NodeLayout {
            kind: NodeLayoutKind::Coil,
            min_pin_row_height: 0.0,
            equal_pin_row_heights: false,
        }
    }

    /// Creates new [`NodeLayout`] with `Sandwich` kind and flexible pin heights.
    #[must_use]
    #[inline]
    pub const fn sandwich() -> Self {
        NodeLayout {
            kind: NodeLayoutKind::Sandwich,
            min_pin_row_height: 0.0,
            equal_pin_row_heights: false,
        }
    }

    /// Creates new [`NodeLayout`] with `FlippedSandwich` kind and flexible pin heights.
    #[must_use]
    #[inline]
    pub const fn flipped_sandwich() -> Self {
        NodeLayout {
            kind: NodeLayoutKind::FlippedSandwich,
            min_pin_row_height: 0.0,
            equal_pin_row_heights: false,
        }
    }

    /// Returns new [`NodeLayout`] with same `kind` and specified pin heights.
    #[must_use]
    #[inline]
    pub const fn with_equal_pin_rows(self) -> Self {
        NodeLayout {
            kind: self.kind,
            min_pin_row_height: self.min_pin_row_height,
            equal_pin_row_heights: true,
        }
    }

    /// Returns new [`NodeLayout`] with same `kind` and specified minimum pin row height.
    #[must_use]
    #[inline]
    pub const fn with_min_pin_row_height(self, min_pin_row_height: f32) -> Self {
        NodeLayout {
            kind: self.kind,
            min_pin_row_height,
            equal_pin_row_heights: self.equal_pin_row_heights,
        }
    }
}

impl From<NodeLayoutKind> for NodeLayout {
    #[inline]
    fn from(kind: NodeLayoutKind) -> Self {
        NodeLayout {
            kind,
            min_pin_row_height: 0.0,
            equal_pin_row_heights: false,
        }
    }
}

impl Default for NodeLayout {
    #[inline]
    fn default() -> Self {
        NodeLayout::coil()
    }
}

#[derive(Clone, Copy, Debug)]
enum OuterHeights<'a> {
    Flexible { rows: &'a [f32] },
    Matching { max: f32 },
    Tight,
}

#[derive(Clone, Copy, Debug)]
struct Heights<'a> {
    rows: &'a [f32],
    outer: OuterHeights<'a>,
    min_outer: f32,
}

impl Heights<'_> {
    fn get(&self, idx: usize) -> (f32, f32) {
        let inner = match self.rows.get(idx) {
            Some(&value) => value,
            None => 0.0,
        };

        let outer = match &self.outer {
            OuterHeights::Flexible { rows } => match rows.get(idx) {
                Some(&outer) => outer.max(inner),
                None => inner,
            },
            OuterHeights::Matching { max } => max.max(inner),
            OuterHeights::Tight => inner,
        };

        (inner, outer.max(self.min_outer))
    }
}

impl NodeLayout {
    fn input_heights(self, state: &NodeState) -> Heights<'_> {
        let rows = state.input_heights().as_slice();

        let outer = match (self.kind, self.equal_pin_row_heights) {
            (NodeLayoutKind::Coil, false) => OuterHeights::Flexible {
                rows: state.output_heights().as_slice(),
            },
            (_, true) => {
                let mut max_height = 0.0f32;
                for &h in state.input_heights() {
                    max_height = max_height.max(h);
                }
                for &h in state.output_heights() {
                    max_height = max_height.max(h);
                }
                OuterHeights::Matching { max: max_height }
            }
            (_, false) => OuterHeights::Tight,
        };

        Heights {
            rows,
            outer,
            min_outer: self.min_pin_row_height,
        }
    }

    fn output_heights(self, state: &'_ NodeState) -> Heights<'_> {
        let rows = state.output_heights().as_slice();

        let outer = match (self.kind, self.equal_pin_row_heights) {
            (NodeLayoutKind::Coil, false) => OuterHeights::Flexible {
                rows: state.input_heights().as_slice(),
            },
            (_, true) => {
                let mut max_height = 0.0f32;
                for &h in state.input_heights() {
                    max_height = max_height.max(h);
                }
                for &h in state.output_heights() {
                    max_height = max_height.max(h);
                }
                OuterHeights::Matching { max: max_height }
            }
            (_, false) => OuterHeights::Tight,
        };

        Heights {
            rows,
            outer,
            min_outer: self.min_pin_row_height,
        }
    }
}

/// Controls style of node selection rect.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "egui-probe", derive(egui_probe::EguiProbe))]
pub struct SelectionStyle {
    /// Margin between selection rect and node frame.
    pub margin: Margin,

    /// Rounding of selection rect.
    pub rounding: CornerRadius,

    /// Fill color of selection rect.
    pub fill: Color32,

    /// Stroke of selection rect.
    pub stroke: Stroke,
}

/// Controls how pins are placed in the node.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "egui-probe", derive(egui_probe::EguiProbe))]
pub enum PinPlacement {
    /// Pins are placed inside the node frame.
    #[default]
    Inside,

    /// Pins are placed on the edge of the node frame.
    Edge,

    /// Pins are placed outside the node frame.
    Outside {
        /// Margin between node frame and pins.
        margin: f32,
    },
}

/// Style for rendering Snarl.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "egui-probe", derive(egui_probe::EguiProbe))]
pub struct SnarlStyle {
    /// Controls how nodes are laid out.
    /// Defaults to [`NodeLayoutKind::Coil`].
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub node_layout: Option<NodeLayout>,

    /// Frame used to draw nodes.
    /// Defaults to [`Frame::window`] constructed from current ui's style.
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_serializing_if = "Option::is_none",
            default,
            with = "serde_frame_option"
        )
    )]
    pub node_frame: Option<Frame>,

    /// Frame used to draw node headers.
    /// Defaults to [`node_frame`] without shadow and transparent fill.
    ///
    /// If set, it should not have shadow and fill should be either opaque of fully transparent
    /// unless layering of header fill color with node fill color is desired.
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_serializing_if = "Option::is_none",
            default,
            with = "serde_frame_option"
        )
    )]
    pub header_frame: Option<Frame>,

    /// Blank space for dragging node by its header.
    /// Elements in the header are placed after this space.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub header_drag_space: Option<Vec2>,

    /// Whether nodes can be collapsed.
    /// If true, headers will have collapsing button.
    /// When collapsed, node will not show its pins, body and footer.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub collapsible: Option<bool>,

    /// Size of pins.
    #[cfg_attr(feature = "egui-probe", egui_probe(range = 0.0..))]
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub pin_size: Option<f32>,

    /// Default fill color for pins.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub pin_fill: Option<Color32>,

    /// Default stroke for pins.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub pin_stroke: Option<Stroke>,

    /// Shape of pins.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub pin_shape: Option<PinShape>,

    /// Placement of pins.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub pin_placement: Option<PinPlacement>,

    /// Width of wires.
    #[cfg_attr(feature = "egui-probe", egui_probe(range = 0.0..))]
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub wire_width: Option<f32>,

    /// Size of wire frame which controls curvature of wires.
    #[cfg_attr(feature = "egui-probe", egui_probe(range = 0.0..))]
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub wire_frame_size: Option<f32>,

    /// Whether to downscale wire frame when nodes are close.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub downscale_wire_frame: Option<bool>,

    /// Weather to upscale wire frame when nodes are far.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub upscale_wire_frame: Option<bool>,

    /// Controls default style of wires.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub wire_style: Option<WireStyle>,

    /// Layer where wires are rendered.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub wire_layer: Option<WireLayer>,

    /// Frame used to draw background
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_serializing_if = "Option::is_none",
            default,
            with = "serde_frame_option"
        )
    )]
    pub bg_frame: Option<Frame>,

    /// Background pattern.
    /// Defaults to [`BackgroundPattern::Grid`].
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub bg_pattern: Option<BackgroundPattern>,

    /// Stroke for background pattern.
    /// Defaults to `ui.visuals().widgets.noninteractive.bg_stroke`.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub bg_pattern_stroke: Option<Stroke>,

    /// Minimum viewport scale that can be set.
    #[cfg_attr(feature = "egui-probe", egui_probe(range = 0.0..=1.0))]
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub min_scale: Option<f32>,

    /// Maximum viewport scale that can be set.
    #[cfg_attr(feature = "egui-probe", egui_probe(range = 1.0..))]
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub max_scale: Option<f32>,

    /// Enable centering by double click on background
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub centering: Option<bool>,

    /// Stroke for selection.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub select_stoke: Option<Stroke>,

    /// Fill for selection.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub select_fill: Option<Color32>,

    /// Flag to control how rect selection works.
    /// If set to true, only nodes fully contained in selection rect will be selected.
    /// If set to false, nodes intersecting with selection rect will be selected.
    pub select_rect_contained: Option<bool>,

    /// Style for node selection.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub select_style: Option<SelectionStyle>,

    /// Controls whether to show magnified text in crisp mode.
    /// This zooms UI style to max scale and scales down the scene.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub crisp_magnified_text: Option<bool>,

    /// Controls smoothness of wire curves.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    #[cfg_attr(
        feature = "egui-probe",
        egui_probe(range = 0.0f32..=10.0f32 by 0.05f32)
    )]
    pub wire_smoothness: Option<f32>,

    /// Whether a magnified view samples wires more finely, so that a curve is as smooth on
    /// screen at every zoom as it is at natural size. Off by default.
    ///
    /// When off, [`SnarlStyle::wire_smoothness`] is a distance in graph units at every zoom.
    /// When on, it is divided by the zoom wherever the view is magnified.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub wire_smoothness_on_screen: Option<bool>,

    /// Whether a node takes the pointer from the wires it covers. Off by default.
    ///
    /// When off, a wire is hovered and acted on wherever the pointer is on its path, also
    /// where a node lies over it. When on, the pointer reaches a wire only where no node is
    /// under it, whichever of the two is painted on top.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub nodes_cover_wires: Option<bool>,

    /// Whether what an output row shows stops short of its pin. Off by default.
    ///
    /// It matters where pins are placed inside the node. When off, the row gives up only the
    /// item spacing on the pin's side, and content as wide as the row runs under the pin.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub output_rows_clear_pins: Option<bool>,

    /// Whether wires can be picked with the primary button and by touch. Off by default.
    ///
    /// When on, a click, a double click or a tap on a wire selects it, and a touch held on it
    /// is reported for the wire. A selected wire is painted as selected and reported as such
    /// to [`SnarlViewer::wire_paint`]. While it is selected, Delete, Backspace, Enter and
    /// Space are taken from the keyboard and reported to [`SnarlViewer::wire_action`], and
    /// Escape drops the selection.
    ///
    /// When off, the view selects no wire on its own and takes no key, and a touch held on a
    /// wire belongs to the canvas unless the wire has a menu. A wire selected with
    /// [`set_selected_wire`] is selected either way.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    pub wire_picking: Option<bool>,

    /// How far the middle of a wire hangs below its taut path, as a share of the distance
    /// between its pins. `0.0`, the default, keeps wires taut.
    ///
    /// The hanging wire is painted and hit tested along the same path.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    #[cfg_attr(
        feature = "egui-probe",
        egui_probe(range = 0.0f32..=1.0f32 by 0.01f32)
    )]
    pub wire_slack: Option<f32>,

    /// How much of a moving pin's motion the middle of its wires lags behind by, from `0.0` to `1.0`.
    /// `0.0`, the default, keeps wires still.
    ///
    /// The lag is bounded, settles on its own, and only bends the path of the wire.
    /// Wires stay still whatever this is set to while egui's `animation_time` is zero.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    #[cfg_attr(
        feature = "egui-probe",
        egui_probe(range = 0.0f32..=1.0f32 by 0.01f32)
    )]
    pub wire_sway: Option<f32>,

    /// Distance from a wire's path within which the pointer counts as on the wire, in screen points.
    ///
    /// It holds at every zoom level. By default the distance is `wire_width`, or 2 if that is
    /// more, in graph units, so it shrinks on screen as the view zooms out.
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "Option::is_none", default)
    )]
    #[cfg_attr(
        feature = "egui-probe",
        egui_probe(range = 0.0f32..=32.0f32 by 0.5f32)
    )]
    pub wire_hit_tolerance: Option<f32>,

    #[doc(hidden)]
    #[cfg_attr(feature = "egui-probe", egui_probe(skip))]
    #[cfg_attr(feature = "serde", serde(skip_serializing, default))]
    /// Do not access other than with .., here to emulate `#[non_exhaustive(pub)]`
    pub _non_exhaustive: (),
}

impl SnarlStyle {
    fn get_node_layout(&self) -> NodeLayout {
        self.node_layout.unwrap_or_default()
    }

    fn get_pin_size(&self, style: &Style) -> f32 {
        self.pin_size.unwrap_or(style.spacing.interact_size.y * 0.6)
    }

    fn get_pin_fill(&self, style: &Style) -> Color32 {
        self.pin_fill
            .unwrap_or(style.visuals.widgets.active.bg_fill)
    }

    fn get_pin_stroke(&self, style: &Style) -> Stroke {
        self.pin_stroke.unwrap_or_else(|| {
            Stroke::new(
                style.visuals.widgets.active.bg_stroke.width,
                style.visuals.widgets.active.bg_stroke.color,
            )
        })
    }

    fn get_pin_shape(&self) -> PinShape {
        self.pin_shape.unwrap_or(PinShape::Circle)
    }

    fn get_pin_placement(&self) -> PinPlacement {
        self.pin_placement.unwrap_or_default()
    }

    fn get_wire_width(&self, style: &Style) -> f32 {
        self.wire_width
            .unwrap_or_else(|| self.get_pin_size(style) * 0.1)
    }

    fn get_wire_frame_size(&self, style: &Style) -> f32 {
        self.wire_frame_size
            .unwrap_or_else(|| self.get_pin_size(style) * 3.0)
    }

    fn get_downscale_wire_frame(&self) -> bool {
        self.downscale_wire_frame.unwrap_or(true)
    }

    fn get_upscale_wire_frame(&self) -> bool {
        self.upscale_wire_frame.unwrap_or(false)
    }

    fn get_wire_style(&self) -> WireStyle {
        self.wire_style.unwrap_or(WireStyle::Bezier5)
    }

    fn get_wire_layer(&self) -> WireLayer {
        self.wire_layer.unwrap_or(WireLayer::BehindNodes)
    }

    fn get_header_drag_space(&self, style: &Style) -> Vec2 {
        self.header_drag_space
            .unwrap_or_else(|| vec2(style.spacing.icon_width, style.spacing.icon_width))
    }

    fn get_collapsible(&self) -> bool {
        self.collapsible.unwrap_or(true)
    }

    fn get_bg_frame(&self, style: &Style) -> Frame {
        self.bg_frame.unwrap_or_else(|| Frame::canvas(style))
    }

    fn get_bg_pattern_stroke(&self, style: &Style) -> Stroke {
        self.bg_pattern_stroke
            .unwrap_or(style.visuals.widgets.noninteractive.bg_stroke)
    }

    fn get_min_scale(&self) -> f32 {
        self.min_scale.unwrap_or(0.2)
    }

    fn get_max_scale(&self) -> f32 {
        self.max_scale.unwrap_or(2.0)
    }

    fn get_node_frame(&self, style: &Style) -> Frame {
        self.node_frame.unwrap_or_else(|| Frame::window(style))
    }

    fn get_header_frame(&self, style: &Style) -> Frame {
        self.header_frame
            .unwrap_or_else(|| self.get_node_frame(style).shadow(Shadow::NONE))
    }

    fn get_centering(&self) -> bool {
        self.centering.unwrap_or(true)
    }

    fn get_select_stroke(&self, style: &Style) -> Stroke {
        self.select_stoke.unwrap_or_else(|| {
            Stroke::new(
                style.visuals.selection.stroke.width,
                style.visuals.selection.stroke.color.gamma_multiply(0.5),
            )
        })
    }

    fn get_select_fill(&self, style: &Style) -> Color32 {
        self.select_fill
            .unwrap_or_else(|| style.visuals.selection.bg_fill.gamma_multiply(0.3))
    }

    fn get_select_rect_contained(&self) -> bool {
        self.select_rect_contained.unwrap_or(false)
    }

    fn get_select_style(&self, style: &Style) -> SelectionStyle {
        self.select_style.unwrap_or_else(|| SelectionStyle {
            margin: style.spacing.window_margin,
            rounding: style.visuals.window_corner_radius,
            fill: self.get_select_fill(style),
            stroke: self.get_select_stroke(style),
        })
    }

    fn get_crisp_magnified_text(&self) -> bool {
        self.crisp_magnified_text.unwrap_or(false)
    }

    fn get_wire_smoothness(&self) -> f32 {
        self.wire_smoothness.unwrap_or(1.0)
    }

    fn get_wire_smoothness_on_screen(&self) -> bool {
        self.wire_smoothness_on_screen.unwrap_or(false)
    }

    fn get_nodes_cover_wires(&self) -> bool {
        self.nodes_cover_wires.unwrap_or(false)
    }

    fn get_output_rows_clear_pins(&self) -> bool {
        self.output_rows_clear_pins.unwrap_or(false)
    }

    fn get_wire_picking(&self) -> bool {
        self.wire_picking.unwrap_or(false)
    }

    fn get_wire_slack(&self) -> f32 {
        match self.wire_slack {
            Some(slack) if slack.is_finite() => slack.clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    fn get_wire_sway(&self) -> f32 {
        match self.wire_sway {
            Some(sway) if sway.is_finite() => sway.clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    /// Half-width of the band in which the pointer counts as on a wire, in graph units.
    fn get_wire_hit_tolerance(&self, wire_width: f32, scale: f32) -> f32 {
        match self.wire_hit_tolerance {
            Some(tolerance) if tolerance.is_finite() && tolerance >= 0.0 && scale > 0.0 => {
                tolerance / scale
            }
            _ => wire_width.max(2.0),
        }
    }
}

#[cfg(feature = "serde")]
mod serde_frame_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    pub struct Frame {
        pub inner_margin: egui::Margin,
        pub outer_margin: egui::Margin,
        pub rounding: egui::CornerRadius,
        pub shadow: egui::epaint::Shadow,
        pub fill: egui::Color32,
        pub stroke: egui::Stroke,
    }

    #[allow(clippy::ref_option)]
    pub fn serialize<S>(frame: &Option<egui::Frame>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match frame {
            Some(frame) => Frame {
                inner_margin: frame.inner_margin,
                outer_margin: frame.outer_margin,
                rounding: frame.corner_radius,
                shadow: frame.shadow,
                fill: frame.fill,
                stroke: frame.stroke,
            }
            .serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<egui::Frame>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let frame_opt = Option::<Frame>::deserialize(deserializer)?;
        Ok(frame_opt.map(|frame| egui::Frame {
            inner_margin: frame.inner_margin,
            outer_margin: frame.outer_margin,
            corner_radius: frame.rounding,
            shadow: frame.shadow,
            fill: frame.fill,
            stroke: frame.stroke,
        }))
    }
}

impl SnarlStyle {
    /// Creates new [`SnarlStyle`] filled with default values.
    #[must_use]
    pub const fn new() -> Self {
        SnarlStyle {
            node_layout: None,
            pin_size: None,
            pin_fill: None,
            pin_stroke: None,
            pin_shape: None,
            pin_placement: None,
            wire_width: None,
            wire_frame_size: None,
            downscale_wire_frame: None,
            upscale_wire_frame: None,
            wire_style: None,
            wire_layer: None,
            header_drag_space: None,
            collapsible: None,

            bg_frame: None,
            bg_pattern: None,
            bg_pattern_stroke: None,

            min_scale: None,
            max_scale: None,
            node_frame: None,
            header_frame: None,
            centering: None,
            select_stoke: None,
            select_fill: None,
            select_rect_contained: None,
            select_style: None,
            crisp_magnified_text: None,
            wire_smoothness: None,
            wire_smoothness_on_screen: None,
            nodes_cover_wires: None,
            output_rows_clear_pins: None,
            wire_picking: None,
            wire_slack: None,
            wire_sway: None,
            wire_hit_tolerance: None,

            _non_exhaustive: (),
        }
    }
}

impl Default for SnarlStyle {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

struct DrawNodeResponse {
    node_moved: Option<(NodeId, Vec2, bool)>,
    node_to_top: Option<NodeId>,
    drag_released: bool,
    pin_hovered: Option<AnyPin>,
    final_rect: Rect,
    pos: Pos2,
    open: bool,
    openness: f32,
    remeasured: bool,
}

struct DrawPinsResponse {
    drag_released: bool,
    pin_hovered: Option<AnyPin>,
    final_rect: Rect,
    new_heights: RowHeights,
}

struct DrawBodyResponse {
    final_rect: Rect,
}

struct PinResponse {
    /// Centre of the pin, where its wires end.
    pos: Pos2,

    /// Rectangle the pin is drawn in and reacts to the pointer in.
    rect: Rect,

    /// Rectangle the pin's row took up as laid out this pass.
    row_rect: Rect,

    /// Id the pin reacts to the pointer under.
    widget_id: Id,

    wire_color: Color32,
    wire_style: WireStyle,
}

/// Widget to display [`Snarl`] graph in [`Ui`].
#[derive(Clone, Copy, Debug)]
pub struct SnarlWidget {
    id_salt: IdSalt,
    id: Option<Id>,
    style: SnarlStyle,
    min_size: Vec2,
    max_size: Vec2,
}

impl Default for SnarlWidget {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl SnarlWidget {
    /// Returns new [`SnarlWidget`] with default parameters.
    #[inline]
    #[must_use]
    pub fn new() -> Self {
        SnarlWidget {
            id_salt: IdSalt::new(":snarl:"),
            id: None,
            style: SnarlStyle::new(),
            min_size: Vec2::ZERO,
            max_size: Vec2::INFINITY,
        }
    }

    /// Assign an explicit and globally unique [`Id`].
    ///
    /// Use this if you want to persist the state of the widget
    /// when it changes position in the widget hierarchy.
    ///
    /// Prefer using [`SnarlWidget::id_salt`] otherwise.
    #[inline]
    #[must_use]
    pub const fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    /// Assign a source for the unique [`Id`]
    ///
    /// It must be locally unique for the current [`Ui`] hierarchy position.
    ///
    /// Ignored if [`SnarlWidget::id`] was set.
    #[inline]
    #[must_use]
    pub fn id_salt(mut self, id_salt: impl egui::AsIdSalt) -> Self {
        self.id_salt = IdSalt::new(id_salt);
        self
    }

    /// Set style parameters for the [`Snarl`] widget.
    #[inline]
    #[must_use]
    pub const fn style(mut self, style: SnarlStyle) -> Self {
        self.style = style;
        self
    }

    /// Set minimum size of the [`Snarl`] widget.
    #[inline]
    #[must_use]
    pub const fn min_size(mut self, min_size: Vec2) -> Self {
        self.min_size = min_size;
        self
    }

    /// Set maximum size of the [`Snarl`] widget.
    #[inline]
    #[must_use]
    pub const fn max_size(mut self, max_size: Vec2) -> Self {
        self.max_size = max_size;
        self
    }

    #[inline]
    fn get_id(&self, ui_id: Id) -> Id {
        self.id.unwrap_or_else(|| ui_id.with(self.id_salt))
    }

    /// Render [`Snarl`] using given viewer and style into the [`Ui`].
    #[inline]
    pub fn show<T, V>(&self, snarl: &mut Snarl<T>, viewer: &mut V, ui: &mut Ui) -> egui::Response
    where
        V: SnarlViewer<T>,
    {
        let snarl_id = self.get_id(ui.scope_id());

        show_snarl(
            snarl_id,
            self.style,
            self.min_size,
            self.max_size,
            snarl,
            viewer,
            ui,
        )
    }
}

/// A connected wire after routing, before it is painted.
struct LaidWire {
    pins: WirePins,
    geometry: Arc<CableGeometry>,
    paint: WirePaint,
    color: Color32,
    tolerance: f32,
}

/// The wire a wire menu was opened for, and where on it.
#[derive(Clone, Copy)]
struct WireMenuTarget {
    pins: WirePins,
    insertion: InsertionAnchor,
}

/// Middle offsets of swaying wires and where their resting middles were last pass.
#[derive(Clone, Default)]
struct WireSways(Arc<HashMap<WirePins, (CableSway, Pos2)>>);

fn default_wire_paint(
    color: Color32,
    width: f32,
    hovered: bool,
    selected: bool,
    select_stroke: Stroke,
) -> WirePaint {
    let body = if hovered || selected {
        width * 1.5
    } else {
        width
    };

    let paint = WirePaint::solid(Stroke::new(body, color)).with_hit_width(width);

    if selected {
        paint.under(Stroke::new(
            select_stroke.width.max(1.0).mul_add(2.0, body),
            select_stroke.color,
        ))
    } else {
        paint
    }
}

#[inline(never)]
fn show_snarl<T, V>(
    snarl_id: Id,
    mut style: SnarlStyle,
    min_size: Vec2,
    max_size: Vec2,
    snarl: &mut Snarl<T>,
    viewer: &mut V,
    ui: &mut Ui,
) -> egui::Response
where
    V: SnarlViewer<T>,
{
    #![allow(clippy::too_many_lines)]

    // A finger lifted from a touch screen leaves no pointer behind, but where it was lifted is
    // still known in the pass that reports the tap or the end of the drag.
    let (global_pointer, modifiers) = ui.ctx().input(|i| {
        (
            i.pointer.latest_pos().or_else(|| i.pointer.interact_pos()),
            i.modifiers,
        )
    });

    let bg_frame = style.get_bg_frame(ui.style());

    let outer_size_bounds = ui.available_size_before_wrap().max(min_size).min(max_size);

    let outer_resp = ui.allocate_response(outer_size_bounds, Sense::hover());

    ui.painter().add(bg_frame.paint(outer_resp.rect));

    let mut content_rect = outer_resp.rect - bg_frame.total_margin();

    // Make sure we don't shrink to the negative:
    content_rect.max.x = content_rect.max.x.max(content_rect.min.x);
    content_rect.max.y = content_rect.max.y.max(content_rect.min.y);

    let parent_layer = ui.layer_id();
    let view_ids = SnarlViewIds::new(snarl_id, parent_layer.order);
    let snarl_layer_id = view_ids.layer_id;

    // The layer this view is shown from may itself be the layer of another graph view.
    let host = ViewHost::enter(ui.ctx(), snarl_id, parent_layer);
    let parent_to_global = ui
        .ctx()
        .layer_transform_to_global(parent_layer)
        .unwrap_or_default();

    ui.ctx().set_sublayer(host.root_layer, snarl_layer_id);

    // A view shown inside this one owns the pointer while the pointer is over it.
    let pointer_in_embedded_view = host.pointer_in_embedded_view(global_pointer);

    let mut min_scale = style.get_min_scale();
    let mut max_scale = style.get_max_scale();

    let ui_rect = content_rect;

    let mut snarl_state =
        SnarlState::load(ui.ctx(), snarl_id, snarl, ui_rect, min_scale, max_scale);

    // The stored transform maps the graph into the coordinates of the `Ui` the view is shown in.
    // That is the screen, unless the view is shown inside another transformed layer.
    let mut to_parent = snarl_state.to_global();

    let clip_rect = ui.clip_rect();

    let mut ui = ui.new_child(
        UiBuilder::new()
            .ui_stack_info(UiStackInfo::new(UiKind::Frame).with_frame(bg_frame))
            .layer_id(snarl_layer_id)
            .max_rect(Rect::EVERYTHING)
            .sense(Sense::click_and_drag()),
    );

    if style.get_crisp_magnified_text() {
        style.scale(max_scale);
        ui.style_mut().scale(max_scale);

        min_scale /= max_scale;
        max_scale = 1.0;
    }

    clamp_scale(&mut to_parent, min_scale, max_scale, ui_rect);

    let mut snarl_resp = ui.response();

    if !pointer_in_embedded_view || snarl_resp.dragged() {
        // Pointer input arrives in screen coordinates, so pan and zoom the composed transform
        // and take the parent's part back out.
        let mut to_global = parent_to_global * to_parent;
        let parent_scale = parent_to_global.scaling;

        Scene::new()
            .zoom_range(min_scale * parent_scale..=max_scale * parent_scale)
            .register_pan_and_zoom(&ui, &mut snarl_resp, &mut to_global);

        if snarl_resp.changed() {
            to_parent = parent_to_global.inverse() * to_global;
            ui.ctx().request_repaint();
        }
    }

    // Inform viewer about current transform.
    viewer.current_transform(&mut to_parent, snarl);

    snarl_state.set_to_global(to_parent);

    let to_parent = to_parent;
    let from_parent = to_parent.inverse();
    let to_global = parent_to_global * to_parent;
    let from_global = to_global.inverse();

    // Graph viewport
    let viewport = (from_parent * ui_rect).round_ui();
    let viewport_clip = from_parent * clip_rect;

    ui.set_clip_rect(viewport.intersect(viewport_clip));
    ui.expand_to_include_rect(viewport);

    // Set transform for snarl layer.
    ui.ctx().set_transform_layer(snarl_layer_id, to_global);

    let transform = SnarlTransform {
        parent_to_global,
        to_parent,
        to_global,
        from_global,
        local_ui_rect: ui_rect,
        global_ui_rect: parent_to_global * ui_rect,
        global_clip_rect: parent_to_global * clip_rect.intersect(ui_rect),
        viewport: ui.clip_rect(),
    };

    host.claim(ui.ctx(), transform.global_clip_rect);

    // Map latest pointer position to graph space.
    let latest_pos = global_pointer.map(|pos| from_global * pos);

    viewer.draw_background(
        style.bg_pattern.as_ref(),
        &viewport,
        &style,
        ui.style(),
        ui.painter(),
        snarl,
    );

    let mut node_moved = None;
    let mut node_to_top = None;

    // Process selection rect.
    let mut rect_selection_ended = None;
    if modifiers.shift || snarl_state.is_rect_selection() {
        let select_resp = ui.interact(snarl_resp.rect, snarl_id.with("select"), Sense::drag());

        if select_resp.dragged_by(PointerButton::Primary)
            && let Some(pos) = select_resp.interact_pointer_pos()
        {
            if snarl_state.is_rect_selection() {
                snarl_state.update_rect_selection(pos);
            } else {
                snarl_state.start_rect_selection(pos);
            }
        }

        if select_resp.drag_stopped_by(PointerButton::Primary) {
            if let Some(select_rect) = snarl_state.rect_selection() {
                rect_selection_ended = Some(select_rect);
            }
            snarl_state.stop_rect_selection();
        }
    }

    let wire_frame_size = style.get_wire_frame_size(ui.style());
    let wire_width = style.get_wire_width(ui.style());
    let wire_layer = style.get_wire_layer();

    // Wires are routed after the nodes are laid out. Those painted behind the nodes go into
    // this slot, which comes before every node in paint order.
    let wires_behind_idx = ui.painter().add(Shape::Noop);

    let mut input_info = HashMap::new();
    let mut output_info = HashMap::new();

    let mut pin_hovered = None;

    let draw_order = snarl_state.update_draw_order(snarl);
    let mut drag_released = false;

    let mut nodes_bb = Rect::NOTHING;
    let mut measured_nodes = Vec::with_capacity(draw_order.len());

    for node_idx in draw_order {
        if !snarl.nodes.contains(node_idx.0) {
            continue;
        }

        // show_node(node_idx);
        let response = draw_node(
            snarl,
            &mut ui,
            node_idx,
            viewer,
            &mut snarl_state,
            &style,
            view_ids,
            &mut input_info,
            modifiers,
            &mut output_info,
        );

        if let Some(response) = response {
            if let Some(v) = response.node_to_top {
                node_to_top = Some(v);
            }
            if let Some(v) = response.node_moved {
                node_moved = Some(v);
            }
            if let Some(v) = response.pin_hovered {
                pin_hovered = Some(v);
            }
            drag_released |= response.drag_released;

            nodes_bb = nodes_bb.union(response.final_rect);

            measured_nodes.push(MeasuredNode {
                id: node_idx,
                open: response.open,
                openness: response.openness,
                draw_order_index: measured_nodes.len(),
                pos: response.pos,
                final_rect: response.final_rect,
                screen_rect: to_global * response.final_rect,
                remeasured: response.remeasured,
            });
        }
    }

    let scale = to_global.scaling;

    // Smoothness is given in graph units. When the style asks for it, a magnified view samples
    // routes more finely, so that a wire is as smooth on screen as it is at natural size.
    let wire_threshold = if style.get_wire_smoothness_on_screen() {
        style.get_wire_smoothness() / scale.max(1.0)
    } else {
        style.get_wire_smoothness()
    };
    let wire_picking = style.get_wire_picking();
    let nodes_cover_wires = style.get_nodes_cover_wires();
    let select_stroke = style.get_select_stroke(ui.style());
    let upscale_wire_frame = style.get_upscale_wire_frame();
    let downscale_wire_frame = style.get_downscale_wire_frame();
    let base_tolerance = style.get_wire_hit_tolerance(wire_width, scale);
    let wire_slack = style.get_wire_slack();

    // Wires only move on their own when the style asks for it and egui animates at all.
    let wire_sway = if ui.style().animation_time > 0.0 {
        style.get_wire_sway()
    } else {
        0.0
    };

    let mut connected_wires: Vec<WirePins> = snarl
        .wires
        .iter()
        .map(|wire| WirePins::new(wire.out_pin, wire.in_pin))
        .collect();

    // The set of wires has no order of its own. Sorting makes hover ties and paint order repeatable.
    connected_wires.sort_unstable();

    if let Some(selected) = snarl_state.selected_wire()
        && connected_wires.binary_search(&selected).is_err()
    {
        snarl_state.select_wire(None);
    }

    // A tap on the canvas is still a candidate for a wire in the pass the finger is lifted.
    let canvas_clicked = snarl_resp
        .flags
        .intersects(Flags::CLICKED | Flags::LONG_TOUCHED);

    let wire_pointer = latest_pos.filter(|&pos| {
        !pointer_in_embedded_view
            && !snarl_state.has_new_wires()
            && !snarl_state.is_rect_selection()
            && (snarl_resp.contains_pointer() || canvas_clicked)
            && transform.viewport.contains(pos)
            && !(nodes_cover_wires
                && measured_nodes
                    .iter()
                    .any(|node| node.final_rect.contains(pos)))
    });

    let sways_id = snarl_id.with("wire-sways");
    let old_sways = if wire_sway > 0.0 {
        ui.ctx()
            .data(|d| d.get_temp::<WireSways>(sways_id))
            .unwrap_or_default()
    } else {
        WireSways::default()
    };
    let mut new_sways = HashMap::new();
    let mut wires_moving = false;
    let stable_dt = ui.input(|i| i.stable_dt);

    let mut laid_wires: Vec<LaidWire> = Vec::with_capacity(connected_wires.len());
    let mut hovered_wire: Option<(usize, CableHit)> = None;

    // Route every wire once. The path made here is the one painted and the one hit tested.
    for &pins in &connected_wires {
        let Some(from_r) = output_info.get(&pins.out_pin) else {
            continue;
        };
        let Some(to_r) = input_info.get(&pins.in_pin) else {
            continue;
        };

        let (from, to) = (from_r.pos, to_r.pos);
        let chord = from.distance(to);

        let mut sag = vec2(0.0, wire_slack * chord);

        if wire_sway > 0.0 {
            let resting_middle = from.lerp(to, 0.5);
            let (mut sway, last_middle) = old_sways
                .0
                .get(&pins)
                .copied()
                .unwrap_or((CableSway::default(), resting_middle));

            wires_moving |= sway.advance(
                resting_middle - last_middle,
                wire_sway,
                (chord * 0.25).min(wire_frame_size * 2.0),
                stable_dt,
            );

            sag += sway.offset();
            new_sways.insert(pins, (sway, resting_middle));
        }

        let wire_style = pick_wire_style(from_r.wire_style, to_r.wire_style);

        let route = WireRoute {
            pins: Some(pins),
            from,
            to,
            style: wire_style,
            frame_size: adjust_frame_size(
                wire_frame_size,
                upscale_wire_frame,
                downscale_wire_frame,
                from,
                to,
            ),
            tolerance: wire_threshold,
            scale,
            sag,
        };

        let geometry = match viewer.wire_route(&route, snarl) {
            Some(geometry) => Arc::new(geometry),
            None => cached_default_route(
                ui.ctx(),
                WireId::Connected {
                    snarl_id,
                    out_pin: pins.out_pin,
                    in_pin: pins.in_pin,
                },
                &route,
            ),
        };

        let color = mix_colors(from_r.wire_color, to_r.wire_color);
        let selected = snarl_state.selected_wire() == Some(pins);

        let paint = viewer.wire_paint(
            &WireView {
                pins: Some(pins),
                geometry: &geometry,
                hovered: false,
                selected,
                color,
                width: wire_width,
                scale,
            },
            default_wire_paint(color, wire_width, false, selected, select_stroke),
            snarl,
        );

        let tolerance = base_tolerance.max(paint.hit_width() * 0.5);

        if let Some(pos) = wire_pointer
            && let Some(hit) = geometry.hit(pos, tolerance)
            && hovered_wire.is_none_or(|(_, nearest)| hit.distance < nearest.distance)
        {
            hovered_wire = Some((laid_wires.len(), hit));
        }

        laid_wires.push(LaidWire {
            pins,
            geometry,
            paint,
            color,
            tolerance,
        });
    }

    if wire_sway > 0.0 {
        ui.ctx()
            .data_mut(|d| d.insert_temp(sways_id, WireSways(Arc::new(new_sways))));
        if wires_moving {
            ui.ctx().request_repaint();
        }
    }

    // What was done to which wire this pass, and where on it.
    let mut wire_event: Option<(WirePins, WireTrigger, CableAnchor)> = None;

    if let Some((index, hit)) = hovered_wire {
        let wire = &mut laid_wires[index];
        let selected = snarl_state.selected_wire() == Some(wire.pins);

        wire.paint = viewer.wire_paint(
            &WireView {
                pins: Some(wire.pins),
                geometry: &wire.geometry,
                hovered: true,
                selected,
                color: wire.color,
                width: wire_width,
                scale,
            },
            default_wire_paint(wire.color, wire_width, true, selected, select_stroke),
            snarl,
        );

        // Unless nodes cover wires, a wire takes clicks wherever the pointer is on its path,
        // as it always has: also where a node lies over it and would take them itself.
        let over_nodes = (!nodes_cover_wires).then(|| {
            ui.interact(
                snarl_resp.rect,
                ui.make_persistent_id(("wire", wire.pins)),
                Sense::click(),
            )
        });
        let clicked = |by: fn(&egui::Response) -> bool| {
            by(&snarl_resp) || over_nodes.as_ref().is_some_and(by)
        };

        let long_touched = clicked(egui::Response::long_touched)
            && (wire_picking || viewer.has_wire_menu(wire.pins, snarl));

        let trigger = if long_touched {
            Some(WireTrigger::LongTouch)
        } else if clicked(egui::Response::long_touched) {
            // The canvas keeps a held touch that the wire does not ask for.
            None
        } else if clicked(|response| response.clicked_by(PointerButton::Secondary)) {
            Some(WireTrigger::SecondaryClick)
        } else if clicked(egui::Response::double_clicked) {
            Some(WireTrigger::DoubleClick)
        } else if clicked(|response| response.clicked_by(PointerButton::Primary)) {
            Some(WireTrigger::Click)
        } else {
            None
        };

        if let Some(trigger) = trigger {
            // The click landed on the wire, so the canvas under it must not also open its
            // menu, drop the selection or recentre the view.
            snarl_resp
                .flags
                .remove(Flags::CLICKED | Flags::LONG_TOUCHED);

            if wire_picking && matches!(trigger, WireTrigger::Click | WireTrigger::DoubleClick) {
                snarl_state.select_wire(Some(wire.pins));
                take_keyboard(ui.ctx(), snarl_id);
            }

            wire_event = Some((wire.pins, trigger, wire.geometry.anchor_at(hit.share)));
        }
    }

    // Keys act on the selected wire of the view a wire was last selected in.
    if wire_event.is_none()
        && let Some(selected) = snarl_state.selected_wire()
        && has_keyboard(ui.ctx(), snarl_id)
        && !ui.ctx().egui_wants_keyboard_input()
        && !egui::Popup::is_any_open(ui.ctx())
        && let Some(wire) = laid_wires.iter().find(|wire| wire.pins == selected)
    {
        let trigger = ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::Delete)
                || input.consume_key(Modifiers::NONE, Key::Backspace)
            {
                Some(Some(WireTrigger::Delete))
            } else if input.consume_key(Modifiers::NONE, Key::Enter)
                || input.consume_key(Modifiers::NONE, Key::Space)
            {
                Some(Some(WireTrigger::Activate))
            } else if input.consume_key(Modifiers::NONE, Key::Escape) {
                Some(None)
            } else {
                None
            }
        });

        match trigger {
            Some(Some(trigger)) => {
                wire_event = Some((selected, trigger, wire.geometry.midpoint()));
            }
            Some(None) => snarl_state.select_wire(None),
            None => {}
        }
    }

    let wire_menu_id = view_ids.wire_menu_popup_id();

    if let Some((pins, trigger, anchor)) = wire_event {
        let insertion = transform.insertion_anchor_from_graph(anchor.pos);

        if trigger.asks_for_menu() && viewer.has_wire_menu(pins, snarl) {
            ui.ctx().data_mut(|d| {
                d.insert_temp(wire_menu_id, WireMenuTarget { pins, insertion });
            });
            egui::Popup::open_id(ui.ctx(), wire_menu_id);
        } else {
            viewer.wire_action(
                &WireAction {
                    wire: pins,
                    trigger,
                    anchor,
                    insertion,
                },
                &mut ui,
                snarl,
            );
        }

        ui.ctx().request_repaint();
    }

    let mut wires_behind = Vec::new();
    let mut wires_above = Vec::new();

    // What wires paint in front of the nodes whichever layer they are in.
    let mut wires_in_front = Vec::new();

    for wire in &laid_wires {
        let shapes = match wire.paint.layer().unwrap_or(wire_layer) {
            WireLayer::BehindNodes => &mut wires_behind,
            WireLayer::AboveNodes => &mut wires_above,
        };
        wire.paint.paint(&wire.geometry, ui.clip_rect(), shapes);
        wire.paint
            .paint_in_front(&wire.geometry, ui.clip_rect(), &mut wires_in_front);
    }

    // Widgets riding on the middle of wires.
    if !snarl_state.has_new_wires() {
        for wire in &laid_wires {
            if !viewer.has_wire_widget(&wire.pins.out_pin, &wire.pins.in_pin, snarl) {
                continue;
            }

            let (Some(from_r), Some(to_r)) = (
                output_info.get(&wire.pins.out_pin),
                input_info.get(&wire.pins.in_pin),
            ) else {
                continue;
            };

            let widget_id = view_ids.wire_midpoint_id(wire.pins);
            let known_size = ui.ctx().data(|d| d.get_temp::<Vec2>(widget_id));
            let widget_rect = Rect::from_center_size(
                wire.geometry.midpoint().pos,
                known_size.unwrap_or(Vec2::ZERO),
            )
            .round_ui();

            if known_size.is_some() {
                let covers_pin =
                    widget_rect.intersects(from_r.rect) || widget_rect.intersects(to_r.rect);

                let behind_node = wire.paint.layer().unwrap_or(wire_layer)
                    == WireLayer::BehindNodes
                    && measured_nodes
                        .iter()
                        .any(|node| node.final_rect.intersects(widget_rect));

                if covers_pin || behind_node || !ui.is_rect_visible(widget_rect) {
                    continue;
                }
            }

            let mut builder = UiBuilder::new()
                .scope_id(widget_id)
                .max_rect(widget_rect)
                .layout(Layout::left_to_right(Align::Center));

            if known_size.is_none() {
                // Measure first, show once the size is known and the widget can be centred.
                builder = builder.sizing_pass().invisible();
            }

            let mut widget_ui = ui.new_child(builder);

            viewer.show_wire_widget(
                &OutPin::new(snarl, wire.pins.out_pin),
                &InPin::new(snarl, wire.pins.in_pin),
                &mut widget_ui,
                snarl,
            );

            let measured_size = widget_ui.min_rect().size();
            if known_size != Some(measured_size) {
                ui.ctx()
                    .data_mut(|d| d.insert_temp(widget_id, measured_size));
                ui.ctx().request_repaint();
            }
        }
    }

    if let Some(select_rect) = rect_selection_ended {
        let select_nodes = measured_nodes.iter().filter_map(|node| {
            let select = if style.get_select_rect_contained() {
                select_rect.contains_rect(node.final_rect)
            } else {
                select_rect.intersects(node.final_rect)
            };

            if select { Some(node.id) } else { None }
        });

        if modifiers.command {
            snarl_state.deselect_many_nodes(select_nodes);
        } else {
            snarl_state.select_many_nodes(!modifiers.shift, select_nodes);
        }
    }

    if let Some(select_rect) = snarl_state.rect_selection() {
        ui.painter().rect(
            select_rect,
            0.0,
            style.get_select_fill(ui.style()),
            style.get_select_stroke(ui.style()),
            StrokeKind::Inside,
        );
    }

    // If right button is clicked while new wire is being dragged, cancel it.
    // This is to provide way to 'not open' the link graph node menu, but just
    // releasing the new wire to empty space.
    //
    // This uses `button_down` directly, instead of `clicked_by` to improve
    // responsiveness of the cancel action.
    if snarl_state.has_new_wires() && ui.input(|x| x.pointer.button_down(PointerButton::Secondary))
    {
        let _ = snarl_state.take_new_wires();
        snarl_resp.flags.remove(Flags::CLICKED);
    }

    // Do centering unless no nodes are present.
    let center_view = snarl_resp.double_clicked() || viewer.center_view(snarl);
    if style.get_centering() && center_view && nodes_bb.is_finite() {
        let nodes_bb = nodes_bb.expand(100.0);
        snarl_state.look_at(nodes_bb, ui_rect, min_scale, max_scale);
    }

    if snarl_resp.clicked_by(PointerButton::Primary) {
        snarl_state.deselect_all_nodes();
        snarl_state.select_wire(None);
    }

    // Wire end position will be overridden when link graph menu is opened.
    let mut wire_end_pos = latest_pos.unwrap_or_else(|| snarl_resp.rect.center());

    if drag_released {
        let new_wires = snarl_state.take_new_wires();
        if new_wires.is_some() {
            ui.ctx().request_repaint();
        }
        match (new_wires, pin_hovered) {
            (Some(NewWires::In(in_pins)), Some(AnyPin::Out(out_pin))) => {
                for in_pin in in_pins {
                    viewer.connect(
                        &OutPin::new(snarl, out_pin),
                        &InPin::new(snarl, in_pin),
                        snarl,
                    );
                }
            }
            (Some(NewWires::Out(out_pins)), Some(AnyPin::In(in_pin))) => {
                for out_pin in out_pins {
                    viewer.connect(
                        &OutPin::new(snarl, out_pin),
                        &InPin::new(snarl, in_pin),
                        snarl,
                    );
                }
            }
            (Some(new_wires), None) if snarl_resp.hovered() => {
                let pins = match &new_wires {
                    NewWires::In(x) => AnyPins::In(x),
                    NewWires::Out(x) => AnyPins::Out(x),
                };

                if viewer.has_dropped_wire_menu(pins, snarl) {
                    // A wire is dropped without connecting to a pin.
                    // Show context menu for the wire drop.
                    snarl_state.set_new_wires_menu(new_wires);

                    // Force open context menu.
                    snarl_resp.flags.insert(Flags::LONG_TOUCHED);
                }
            }
            _ => {}
        }
    }

    // Where the open menu inserts. Captured when a menu opens and kept while it stays open,
    // so it does not follow the popup when egui moves the popup to keep it on screen.
    let mut active_insertion_anchor = None;

    let anchor_id = view_ids.graph_menu_popup_id();
    // Lifting the last finger clears the pointer, even with the menu still open.
    let menu_pos =
        if !snarl_resp.secondary_clicked() && egui::Popup::is_id_open(ui.ctx(), anchor_id) {
            ui.ctx()
                .data(|d| d.get_temp::<InsertionAnchor>(anchor_id))
                .map(|a| a.screen_pos)
        } else {
            None
        };
    if let Some(interact_pos) = menu_pos.or_else(|| ui.ctx().input(|i| i.pointer.interact_pos())) {
        if let Some(new_wires) = snarl_state.take_new_wires_menu() {
            let pins = match &new_wires {
                NewWires::In(x) => AnyPins::In(x),
                NewWires::Out(x) => AnyPins::Out(x),
            };

            if viewer.has_dropped_wire_menu(pins, snarl) {
                let popup_id = view_ids.dropped_wire_popup_id();
                let pos_id = snarl_id.with("dropped_wire_pos");
                let force_open = snarl_resp.flags.contains(Flags::LONG_TOUCHED);

                if force_open {
                    let pos = from_global * interact_pos;
                    ui.ctx().data_mut(|d| d.insert_temp(pos_id, pos));
                    egui::Popup::open_id(ui.ctx(), popup_id);
                }

                let menu_pos = ui.ctx().data(|d| {
                    d.get_temp::<Pos2>(pos_id)
                        .unwrap_or(from_global * interact_pos)
                });

                egui::Popup::context_menu(&snarl_resp)
                    .id(popup_id)
                    .close_behavior(viewer.menu_close_behavior())
                    .show(|ui| {
                        let pins = match &new_wires {
                            NewWires::In(x) => AnyPins::In(x),
                            NewWires::Out(x) => AnyPins::Out(x),
                        };
                        wire_end_pos = menu_pos;
                        active_insertion_anchor =
                            Some(transform.insertion_anchor_from_graph(menu_pos));
                        viewer.show_dropped_wire_menu(menu_pos, ui, pins, snarl);
                        snarl_state.set_new_wires_menu(new_wires);
                    });
            }
        } else if viewer.has_graph_menu(interact_pos, snarl) {
            if snarl_resp.secondary_clicked() {
                let anchor = transform.insertion_anchor_from_screen(interact_pos);
                ui.ctx().data_mut(|d| d.insert_temp(anchor_id, anchor));
            }

            let anchor = ui
                .ctx()
                .data(|d| d.get_temp::<InsertionAnchor>(anchor_id))
                .unwrap_or_else(|| transform.insertion_anchor_from_screen(interact_pos));

            egui::Popup::context_menu(&snarl_resp)
                .id(anchor_id)
                .close_behavior(viewer.menu_close_behavior())
                .show(|ui| {
                    active_insertion_anchor = Some(anchor);
                    viewer.show_graph_menu(
                        anchor.graph_pos,
                        snarl_state.selected_nodes(),
                        ui,
                        snarl,
                    );
                });
        }
    }

    if egui::Popup::is_id_open(ui.ctx(), wire_menu_id) {
        let target = ui
            .ctx()
            .data(|d| d.get_temp::<WireMenuTarget>(wire_menu_id))
            .filter(|target| connected_wires.binary_search(&target.pins).is_ok());

        if let Some(target) = target {
            egui::Popup::context_menu(&snarl_resp)
                .id(wire_menu_id)
                .open_memory(None)
                .anchor(egui::PopupAnchor::Position(
                    target.insertion.visible_screen_pos,
                ))
                .close_behavior(viewer.menu_close_behavior())
                .show(|ui| {
                    active_insertion_anchor = Some(target.insertion);
                    viewer.show_wire_menu(target.pins, target.insertion, ui, snarl);
                });
        } else {
            // The wire is gone, and its menu with it.
            egui::Popup::close_id(ui.ctx(), wire_menu_id);
        }
    }

    // Wires still being dragged are routed and painted like connected ones, but never hit tested.
    let new_wire_ends: SmallVec<[WireEnd; 4]> = match snarl_state.new_wires() {
        None => SmallVec::new(),
        Some(NewWires::In(in_pins)) => in_pins
            .iter()
            .filter_map(|&in_pin| {
                let to_r = input_info.get(&in_pin)?;
                Some((
                    WireId::NewInput { snarl_id, in_pin },
                    wire_end_pos,
                    to_r.pos,
                    to_r.wire_color,
                    to_r.wire_style,
                ))
            })
            .collect(),
        Some(NewWires::Out(out_pins)) => out_pins
            .iter()
            .filter_map(|&out_pin| {
                let from_r = output_info.get(&out_pin)?;
                Some((
                    WireId::NewOutput { snarl_id, out_pin },
                    from_r.pos,
                    wire_end_pos,
                    from_r.wire_color,
                    from_r.wire_style,
                ))
            })
            .collect(),
    };

    for (wire_id, from, to, color, wire_style) in new_wire_ends {
        let route = WireRoute {
            pins: None,
            from,
            to,
            style: wire_style,
            frame_size: adjust_frame_size(
                wire_frame_size,
                upscale_wire_frame,
                downscale_wire_frame,
                from,
                to,
            ),
            tolerance: wire_threshold,
            scale,
            sag: vec2(0.0, wire_slack * from.distance(to)),
        };

        let geometry = match viewer.wire_route(&route, snarl) {
            Some(geometry) => Arc::new(geometry),
            None => cached_default_route(ui.ctx(), wire_id, &route),
        };

        let paint = viewer.wire_paint(
            &WireView {
                pins: None,
                geometry: &geometry,
                hovered: false,
                selected: false,
                color,
                width: wire_width,
                scale,
            },
            default_wire_paint(color, wire_width, false, false, select_stroke),
            snarl,
        );

        let shapes = match paint.layer().unwrap_or(wire_layer) {
            WireLayer::BehindNodes => &mut wires_behind,
            WireLayer::AboveNodes => &mut wires_above,
        };
        paint.paint(&geometry, ui.clip_rect(), shapes);
        paint.paint_in_front(&geometry, ui.clip_rect(), &mut wires_in_front);
    }

    ui.painter().set(wires_behind_idx, Shape::Vec(wires_behind));
    if !wires_above.is_empty() {
        ui.painter().add(Shape::Vec(wires_above));
    }
    if !wires_in_front.is_empty() {
        ui.painter().add(Shape::Vec(wires_in_front));
    }

    ui.advance_cursor_after_rect(Rect::from_min_size(snarl_resp.rect.min, Vec2::ZERO));

    if let Some(node) = node_to_top
        && snarl.nodes.contains(node.0)
    {
        snarl_state.node_to_top(node);
    }

    if let Some((node_id, delta, finished)) = node_moved
        && snarl.nodes.contains(node_id.0)
    {
        ui.ctx().request_repaint();
        if snarl_state.selected_nodes().contains(&node_id) {
            move_nodes(snarl_state.selected_nodes(), delta, finished, snarl, viewer);
        } else {
            move_nodes(&[node_id], delta, finished, snarl, viewer);
        }
    }

    if let Some(selected_nodes) =
        viewer.selected_nodes(snarl_state.selected_nodes(), &mut ui, snarl)
    {
        snarl_state.select_many_nodes(true, selected_nodes.into_iter());
    }

    let measure_pin = |pin: AnyPin, measured: &PinResponse| MeasuredPin {
        pin,
        widget_id: measured.widget_id,
        graph_center: measured.pos,
        screen_center: to_global * measured.pos,
        graph_rect: measured.rect,
        row_rect: measured.row_rect,
        wire_color: measured.wire_color,
        wire_style: measured.wire_style,
    };

    let selected_wire = snarl_state.selected_wire();
    let hovered_pins = hovered_wire.map(|(index, _)| laid_wires[index].pins);

    let anatomy = SnarlAnatomy {
        view_ids,
        transform,
        nodes: measured_nodes,
        input_pins: input_info
            .iter()
            .map(|(&pin, measured)| (pin, measure_pin(AnyPin::In(pin), measured)))
            .collect(),
        output_pins: output_info
            .iter()
            .map(|(&pin, measured)| (pin, measure_pin(AnyPin::Out(pin), measured)))
            .collect(),
        wires: laid_wires
            .into_iter()
            .map(|wire| MeasuredWire {
                hovered: hovered_pins == Some(wire.pins),
                selected: selected_wire == Some(wire.pins),
                pins: wire.pins,
                geometry: wire.geometry,
                paint: wire.paint,
                hit_tolerance: wire.tolerance,
            })
            .collect(),
        active_insertion_anchor,
        selected_nodes: snarl_state.selected_nodes().to_vec(),
        selected_wire,
        embedded: host.parent_view.is_some(),
        pointer_in_embedded_view,
    }
    .store(ui.ctx());

    viewer.measured(&anatomy, &mut ui, snarl);

    snarl_state.store(snarl, ui.ctx());

    snarl_resp
}

fn move_nodes<T, V: SnarlViewer<T>>(
    nodes: &[NodeId],
    delta: Vec2,
    finished: bool,
    snarl: &mut Snarl<T>,
    viewer: &mut V,
) {
    // A selection supplied by the viewer may name nodes it has since removed.
    for node_id in nodes {
        if let Some(node) = snarl.nodes.get_mut(node_id.0) {
            node.pos += delta;
        }
    }
    viewer.nodes_moved(nodes, delta, finished, snarl);
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
fn draw_inputs<T, V>(
    snarl: &mut Snarl<T>,
    viewer: &mut V,
    node: NodeId,
    inputs: &[InPin],
    pin_size: f32,
    style: &SnarlStyle,
    node_ui: &mut Ui,
    inputs_rect: Rect,
    payload_clip_rect: Rect,
    input_x: f32,
    min_pin_y_top: f32,
    min_pin_y_bottom: f32,
    input_spacing: Option<f32>,
    snarl_state: &mut SnarlState,
    modifiers: Modifiers,
    input_positions: &mut HashMap<InPinId, PinResponse>,
    heights: Heights,
    view_ids: SnarlViewIds,
) -> DrawPinsResponse
where
    V: SnarlViewer<T>,
{
    let mut drag_released = false;
    let mut pin_hovered = None;

    // Input pins on the left.
    let mut inputs_ui = node_ui.new_child(
        UiBuilder::new()
            .max_rect(inputs_rect.round_ui())
            .layout(Layout::top_down(Align::Min))
            .id_salt("inputs"),
    );

    let snarl_clip_rect = node_ui.clip_rect();
    inputs_ui.shrink_clip_rect(payload_clip_rect);

    let pin_layout = Layout::left_to_right(Align::Min);
    let mut new_heights = SmallVec::with_capacity(inputs.len());

    for in_pin in inputs {
        // Show input pin.
        let cursor = inputs_ui.cursor();
        let (height, height_outer) = heights.get(in_pin.id.input);

        let margin = (height_outer - height) / 2.0;
        let outer_rect = cursor.with_max_y(cursor.top() + height_outer);
        let inner_rect = outer_rect.shrink2(vec2(0.0, margin));

        let builder = UiBuilder::new().layout(pin_layout).max_rect(inner_rect);

        inputs_ui.scope_builder(builder, |pin_ui| {
            if let Some(input_spacing) = input_spacing {
                let min = pin_ui.next_widget_position();
                pin_ui.advance_cursor_after_rect(Rect::from_min_size(
                    min,
                    vec2(input_spacing, pin_size),
                ));
            }

            let y0 = pin_ui.max_rect().min.y;

            // Show input content
            let snarl_pin = viewer.show_input(in_pin, pin_ui, snarl);
            if !snarl.nodes.contains(node.0) {
                // If removed
                return;
            }

            // The row was allotted the height its content had last pass. Place the pin on the
            // row as its content measured just now, so a row that wraps or resizes carries
            // its pin with it in the same pass.
            let row_rect = pin_ui.min_rect();
            let y1 = row_rect.max.y.max(y0);

            let pin_rect = snarl_pin.pin_rect(
                input_x,
                min_pin_y_top.max(y0),
                min_pin_y_bottom.max(y1),
                snarl_pin.pin_size(pin_size).max(0.0),
            );

            // Interact with pin shape.
            pin_ui.set_clip_rect(snarl_clip_rect);

            // The id names the pin, not its place among the widgets of the row, so it survives
            // rows gaining and losing widgets.
            let widget_id = view_ids.in_pin_id(in_pin.id);
            let r = pin_ui.interact(pin_rect, widget_id, Sense::click_and_drag());

            pin_ui.skip_ahead_auto_ids(1);

            if r.clicked_by(PointerButton::Secondary) {
                if snarl_state.has_new_wires() {
                    snarl_state.remove_new_wire_in(in_pin.id);
                } else {
                    viewer.drop_inputs(in_pin, snarl);
                    if !snarl.nodes.contains(node.0) {
                        // If removed
                        return;
                    }
                }
            }
            if r.drag_started_by(PointerButton::Primary) {
                if modifiers.command {
                    snarl_state.start_new_wires_out(&in_pin.remotes);
                    if !modifiers.shift {
                        snarl.drop_inputs(in_pin.id);
                        if !snarl.nodes.contains(node.0) {
                            // If removed
                            return;
                        }
                    }
                } else {
                    snarl_state.start_new_wire_in(in_pin.id);
                }
            }

            if r.drag_stopped() {
                drag_released = true;
            }

            let mut visual_pin_rect = r.rect;

            if r.contains_pointer() {
                if snarl_state.has_new_wires_in() {
                    if modifiers.shift && !modifiers.command {
                        snarl_state.add_new_wire_in(in_pin.id);
                    }
                    if !modifiers.shift && modifiers.command {
                        snarl_state.remove_new_wire_in(in_pin.id);
                    }
                }
                pin_hovered = Some(AnyPin::In(in_pin.id));
                visual_pin_rect = visual_pin_rect.scale_from_center(1.2);
            }

            let wire_info =
                snarl_pin.draw(style, pin_ui.style(), visual_pin_rect, pin_ui.painter());

            input_positions.insert(
                in_pin.id,
                PinResponse {
                    pos: r.rect.center(),
                    rect: r.rect,
                    row_rect,
                    widget_id,
                    wire_color: wire_info.color,
                    wire_style: wire_info.style,
                },
            );

            new_heights.push(pin_ui.min_rect().height());

            pin_ui.expand_to_include_y(outer_rect.bottom());
        });
    }

    let final_rect = inputs_ui.min_rect();
    node_ui.expand_to_include_rect(final_rect.intersect(payload_clip_rect));

    DrawPinsResponse {
        drag_released,
        pin_hovered,
        final_rect,
        new_heights,
    }
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)]
fn draw_outputs<T, V>(
    snarl: &mut Snarl<T>,
    viewer: &mut V,
    node: NodeId,
    outputs: &[OutPin],
    pin_size: f32,
    style: &SnarlStyle,
    node_ui: &mut Ui,
    outputs_rect: Rect,
    payload_clip_rect: Rect,
    output_x: f32,
    min_pin_y_top: f32,
    min_pin_y_bottom: f32,
    output_spacing: Option<f32>,
    snarl_state: &mut SnarlState,
    modifiers: Modifiers,
    output_positions: &mut HashMap<OutPinId, PinResponse>,
    heights: Heights,
    view_ids: SnarlViewIds,
) -> DrawPinsResponse
where
    V: SnarlViewer<T>,
{
    let mut drag_released = false;
    let mut pin_hovered = None;

    let mut outputs_ui = node_ui.new_child(
        UiBuilder::new()
            .max_rect(outputs_rect.round_ui())
            .layout(Layout::top_down(Align::Max))
            .id_salt("outputs"),
    );

    let snarl_clip_rect = node_ui.clip_rect();
    outputs_ui.shrink_clip_rect(payload_clip_rect);

    let pin_layout = Layout::right_to_left(Align::Min);
    let mut new_heights = SmallVec::with_capacity(outputs.len());

    // Output pins on the right.
    for out_pin in outputs {
        // Show output pin.
        let cursor = outputs_ui.cursor();
        let (height, height_outer) = heights.get(out_pin.id.output);

        let margin = (height_outer - height) / 2.0;
        let outer_rect = cursor.with_max_y(cursor.top() + height_outer);
        let inner_rect = outer_rect.shrink2(vec2(0.0, margin));

        let builder = UiBuilder::new().layout(pin_layout).max_rect(inner_rect);

        outputs_ui.scope_builder(builder, |pin_ui| {
            // Allocate space for pin shape.
            if let Some(output_spacing) = output_spacing {
                // The row is laid out right to left. Space that ends at the cursor keeps
                // the content clear of the pin; space that starts there, as it always
                // has, gives up only the item spacing.
                let cursor = pin_ui.next_widget_position();
                let left = if style.get_output_rows_clear_pins() {
                    cursor.x - output_spacing
                } else {
                    cursor.x
                };
                pin_ui.advance_cursor_after_rect(Rect::from_min_size(
                    pos2(left, cursor.y),
                    vec2(output_spacing, pin_size),
                ));
            }

            let y0 = pin_ui.max_rect().min.y;

            // Show output content
            let snarl_pin = viewer.show_output(out_pin, pin_ui, snarl);
            if !snarl.nodes.contains(node.0) {
                // If removed
                return;
            }

            // See `draw_inputs`: the pin follows the row as measured this pass.
            let row_rect = pin_ui.min_rect();
            let y1 = row_rect.max.y.max(y0);

            let pin_rect = snarl_pin.pin_rect(
                output_x,
                min_pin_y_top.max(y0),
                min_pin_y_bottom.max(y1),
                snarl_pin.pin_size(pin_size).max(0.0),
            );

            pin_ui.set_clip_rect(snarl_clip_rect);

            let widget_id = view_ids.out_pin_id(out_pin.id);
            let r = pin_ui.interact(pin_rect, widget_id, Sense::click_and_drag());

            pin_ui.skip_ahead_auto_ids(1);

            if r.clicked_by(PointerButton::Secondary) {
                if snarl_state.has_new_wires() {
                    snarl_state.remove_new_wire_out(out_pin.id);
                } else {
                    viewer.drop_outputs(out_pin, snarl);
                    if !snarl.nodes.contains(node.0) {
                        // If removed
                        return;
                    }
                }
            }
            if r.drag_started_by(PointerButton::Primary) {
                if modifiers.command {
                    snarl_state.start_new_wires_in(&out_pin.remotes);

                    if !modifiers.shift {
                        snarl.drop_outputs(out_pin.id);
                        if !snarl.nodes.contains(node.0) {
                            // If removed
                            return;
                        }
                    }
                } else {
                    snarl_state.start_new_wire_out(out_pin.id);
                }
            }

            if r.drag_stopped() {
                drag_released = true;
            }

            let mut visual_pin_rect = r.rect;

            if r.contains_pointer() {
                if snarl_state.has_new_wires_out() {
                    if modifiers.shift && !modifiers.command {
                        snarl_state.add_new_wire_out(out_pin.id);
                    }
                    if !modifiers.shift && modifiers.command {
                        snarl_state.remove_new_wire_out(out_pin.id);
                    }
                }
                pin_hovered = Some(AnyPin::Out(out_pin.id));
                visual_pin_rect = visual_pin_rect.scale_from_center(1.2);
            }

            let wire_info =
                snarl_pin.draw(style, pin_ui.style(), visual_pin_rect, pin_ui.painter());

            output_positions.insert(
                out_pin.id,
                PinResponse {
                    pos: r.rect.center(),
                    rect: r.rect,
                    row_rect,
                    widget_id,
                    wire_color: wire_info.color,
                    wire_style: wire_info.style,
                },
            );

            new_heights.push(pin_ui.min_rect().height());

            pin_ui.expand_to_include_y(outer_rect.bottom());
        });
    }
    let final_rect = outputs_ui.min_rect();
    node_ui.expand_to_include_rect(final_rect.intersect(payload_clip_rect));

    DrawPinsResponse {
        drag_released,
        pin_hovered,
        final_rect,
        new_heights,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_body<T, V>(
    snarl: &mut Snarl<T>,
    viewer: &mut V,
    node: NodeId,
    inputs: &[InPin],
    outputs: &[OutPin],
    ui: &mut Ui,
    body_rect: Rect,
    payload_clip_rect: Rect,
    _snarl_state: &SnarlState,
) -> DrawBodyResponse
where
    V: SnarlViewer<T>,
{
    let mut body_ui = ui.new_child(
        UiBuilder::new()
            .max_rect(body_rect.round_ui())
            .layout(Layout::left_to_right(Align::Min))
            .id_salt("body"),
    );

    body_ui.shrink_clip_rect(payload_clip_rect);

    viewer.show_body(node, inputs, outputs, &mut body_ui, snarl);

    let final_rect = body_ui.min_rect();
    ui.expand_to_include_rect(final_rect.intersect(payload_clip_rect));
    // node_state.set_body_width(body_size.x);

    DrawBodyResponse { final_rect }
}

//First step for split big function to parts
/// Draw one node. Return Pins info
#[inline]
#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
fn draw_node<T, V>(
    snarl: &mut Snarl<T>,
    ui: &mut Ui,
    node: NodeId,
    viewer: &mut V,
    snarl_state: &mut SnarlState,
    style: &SnarlStyle,
    view_ids: SnarlViewIds,
    input_positions: &mut HashMap<InPinId, PinResponse>,
    modifiers: Modifiers,
    output_positions: &mut HashMap<OutPinId, PinResponse>,
) -> Option<DrawNodeResponse>
where
    V: SnarlViewer<T>,
{
    let Node {
        pos,
        open,
        ref value,
    } = snarl.nodes[node.0];

    // Collect pins
    let inputs_count = viewer.inputs(value);
    let outputs_count = viewer.outputs(value);

    let inputs = (0..inputs_count)
        .map(|idx| InPin::new(snarl, InPinId { node, input: idx }))
        .collect::<Vec<_>>();

    let outputs = (0..outputs_count)
        .map(|idx| OutPin::new(snarl, OutPinId { node, output: idx }))
        .collect::<Vec<_>>();

    let node_pos = pos.round_ui();

    // Generate persistent id for the node.
    let node_id = view_ids.node_id(node);

    let openness = ui.ctx().animate_bool(node_id, open);

    let mut node_state = NodeState::load(ui.ctx(), node_id, ui.spacing());

    let node_rect = node_state.node_rect(node_pos, openness);

    let mut node_to_top = None;
    let mut node_moved = None;
    let mut drag_released = false;
    let mut pin_hovered = None;

    let node_frame = viewer.node_frame(
        style.get_node_frame(ui.style()),
        node,
        &inputs,
        &outputs,
        snarl,
    );

    let header_frame = viewer.header_frame(
        style.get_header_frame(ui.style()),
        node,
        &inputs,
        &outputs,
        snarl,
    );

    // Rect for node + frame margin.
    let node_frame_rect = node_rect + node_frame.total_margin();

    if snarl_state.selected_nodes().contains(&node) {
        let select_style = style.get_select_style(ui.style());

        let select_rect = node_frame_rect + select_style.margin;

        ui.painter().rect(
            select_rect,
            select_style.rounding,
            select_style.fill,
            select_style.stroke,
            StrokeKind::Inside,
        );
    }

    // Size of the pin.
    // Side of the square or diameter of the circle.
    let pin_size = style.get_pin_size(ui.style()).max(0.0);

    let pin_placement = style.get_pin_placement();

    let header_drag_space = style.get_header_drag_space(ui.style()).max(Vec2::ZERO);

    if !snarl.nodes.contains(node.0) {
        node_state.clear(ui.ctx());
        // If removed
        return None;
    }

    let node_ui = &mut ui.new_child(
        UiBuilder::new()
            .max_rect(node_frame_rect.round_ui())
            .layout(Layout::top_down(Align::Center))
            .scope_id(node_id),
    );

    // Interact with node frame.
    let r = node_ui.interact(
        node_frame_rect.round_ui(),
        view_ids.node_frame_id(node),
        Sense::click_and_drag(),
    );

    let drag_stopped = r.drag_stopped_by(PointerButton::Primary);
    if !modifiers.shift
        && !modifiers.command
        && (r.dragged_by(PointerButton::Primary) || drag_stopped)
    {
        node_moved = Some((node, r.drag_delta(), drag_stopped));
    }

    if r.clicked_by(PointerButton::Primary) || r.dragged_by(PointerButton::Primary) {
        if modifiers.shift {
            snarl_state.select_one_node(modifiers.command, node);
        } else if modifiers.command {
            snarl_state.deselect_one_node(node);
        }
    }

    if r.clicked() || r.dragged() {
        node_to_top = Some(node);
    }

    if viewer.has_node_menu(&snarl.nodes[node.0].value) {
        egui::Popup::context_menu(&r)
            .close_behavior(viewer.menu_close_behavior())
            .show(|ui| {
                viewer.show_node_menu(
                    node,
                    &inputs,
                    &outputs,
                    snarl_state.selected_nodes(),
                    ui,
                    snarl,
                );
            });

        if !snarl.nodes.contains(node.0) {
            node_state.clear(ui.ctx());
            return None;
        }
    }

    if viewer.has_on_hover_popup(&snarl.nodes[node.0].value) {
        r.on_hover_ui_at_pointer(|ui| {
            viewer.show_on_hover_popup(node, &inputs, &outputs, ui, snarl);
        });

        if !snarl.nodes.contains(node.0) {
            node_state.clear(ui.ctx());
            // If removed
            return None;
        }
    }

    let mut new_pins_size = Vec2::ZERO;

    let r = node_frame.show(node_ui, |ui| {
        if viewer.has_node_style(node, &inputs, &outputs, snarl) {
            viewer.apply_node_style(ui.style_mut(), node, &inputs, &outputs, snarl);
        }

        // Input pins' center side by X axis.
        let input_x = match pin_placement {
            PinPlacement::Inside => pin_size.mul_add(
                0.5,
                node_frame_rect.left() + node_frame.inner_margin.leftf(),
            ),
            PinPlacement::Edge => node_frame_rect.left(),
            PinPlacement::Outside { margin } => {
                pin_size.mul_add(-0.5, node_frame_rect.left() - margin)
            }
        };

        // Input pins' spacing required.
        let input_spacing = match pin_placement {
            PinPlacement::Inside => Some(pin_size),
            PinPlacement::Edge => Some(
                pin_size
                    .mul_add(0.5, -node_frame.inner_margin.leftf())
                    .max(0.0),
            ),
            PinPlacement::Outside { .. } => None,
        };

        // Output pins' center side by X axis.
        let output_x = match pin_placement {
            PinPlacement::Inside => pin_size.mul_add(
                -0.5,
                node_frame_rect.right() - node_frame.inner_margin.rightf(),
            ),
            PinPlacement::Edge => node_frame_rect.right(),
            PinPlacement::Outside { margin } => {
                pin_size.mul_add(0.5, node_frame_rect.right() + margin)
            }
        };

        // Output pins' spacing required.
        let output_spacing = match pin_placement {
            PinPlacement::Inside => Some(pin_size),
            PinPlacement::Edge => Some(
                pin_size
                    .mul_add(0.5, -node_frame.inner_margin.rightf())
                    .max(0.0),
            ),
            PinPlacement::Outside { .. } => None,
        };

        // Input/output pin block

        if (openness < 1.0 && open) || (openness > 0.0 && !open) {
            ui.ctx().request_repaint();
        }

        // Pins are placed under the header and must not go outside of the header frame.
        let payload_rect = Rect::from_min_max(
            pos2(
                node_rect.min.x,
                node_rect.min.y
                    + node_state.header_height()
                    + header_frame.total_margin().bottom
                    + ui.spacing().item_spacing.y
                    - node_state.payload_offset(openness),
            ),
            node_rect.max,
        );

        let node_layout =
            viewer.node_layout(style.get_node_layout(), node, &inputs, &outputs, snarl);

        let payload_clip_rect =
            Rect::from_min_max(node_rect.min, pos2(node_rect.max.x, f32::INFINITY));

        let pins_rect = match node_layout.kind {
            NodeLayoutKind::Coil => {
                // Show input pins.
                let r = draw_inputs(
                    snarl,
                    viewer,
                    node,
                    &inputs,
                    pin_size,
                    style,
                    ui,
                    payload_rect,
                    payload_clip_rect,
                    input_x,
                    node_rect.min.y,
                    node_rect.min.y + node_state.header_height(),
                    input_spacing,
                    snarl_state,
                    modifiers,
                    input_positions,
                    node_layout.input_heights(&node_state),
                    view_ids,
                );

                let new_input_heights = r.new_heights;

                drag_released |= r.drag_released;

                if r.pin_hovered.is_some() {
                    pin_hovered = r.pin_hovered;
                }

                let inputs_rect = r.final_rect;
                let inputs_size = inputs_rect.size();

                if !snarl.nodes.contains(node.0) {
                    // If removed
                    return;
                }

                // Show output pins.

                let r = draw_outputs(
                    snarl,
                    viewer,
                    node,
                    &outputs,
                    pin_size,
                    style,
                    ui,
                    payload_rect,
                    payload_clip_rect,
                    output_x,
                    node_rect.min.y,
                    node_rect.min.y + node_state.header_height(),
                    output_spacing,
                    snarl_state,
                    modifiers,
                    output_positions,
                    node_layout.output_heights(&node_state),
                    view_ids,
                );

                let new_output_heights = r.new_heights;

                drag_released |= r.drag_released;

                if r.pin_hovered.is_some() {
                    pin_hovered = r.pin_hovered;
                }

                let outputs_rect = r.final_rect;
                let outputs_size = outputs_rect.size();

                if !snarl.nodes.contains(node.0) {
                    // If removed
                    return;
                }

                node_state.set_input_heights(new_input_heights);
                node_state.set_output_heights(new_output_heights);

                new_pins_size = vec2(
                    inputs_size.x + outputs_size.x + ui.spacing().item_spacing.x,
                    f32::max(inputs_size.y, outputs_size.y),
                );

                let mut pins_rect = inputs_rect.union(outputs_rect);

                // Show body if there's one.
                if viewer.has_body(&snarl.nodes.get(node.0).unwrap().value) {
                    let body_rect = Rect::from_min_max(
                        pos2(
                            inputs_rect.right() + ui.spacing().item_spacing.x,
                            payload_rect.top(),
                        ),
                        pos2(
                            outputs_rect.left() - ui.spacing().item_spacing.x,
                            payload_rect.bottom(),
                        ),
                    );

                    let r = draw_body(
                        snarl,
                        viewer,
                        node,
                        &inputs,
                        &outputs,
                        ui,
                        body_rect,
                        payload_clip_rect,
                        snarl_state,
                    );

                    new_pins_size.x += r.final_rect.width() + ui.spacing().item_spacing.x;
                    new_pins_size.y = f32::max(new_pins_size.y, r.final_rect.height());

                    pins_rect = pins_rect.union(body_rect);

                    if !snarl.nodes.contains(node.0) {
                        // If removed
                        return;
                    }
                }

                pins_rect
            }
            NodeLayoutKind::Sandwich => {
                // Show input pins.

                let r = draw_inputs(
                    snarl,
                    viewer,
                    node,
                    &inputs,
                    pin_size,
                    style,
                    ui,
                    payload_rect,
                    payload_clip_rect,
                    input_x,
                    node_rect.min.y,
                    node_rect.min.y + node_state.header_height(),
                    input_spacing,
                    snarl_state,
                    modifiers,
                    input_positions,
                    node_layout.input_heights(&node_state),
                    view_ids,
                );

                let new_input_heights = r.new_heights;

                drag_released |= r.drag_released;

                if r.pin_hovered.is_some() {
                    pin_hovered = r.pin_hovered;
                }

                let inputs_rect = r.final_rect;

                new_pins_size = inputs_rect.size();

                let mut next_y = inputs_rect.bottom() + ui.spacing().item_spacing.y;

                if !snarl.nodes.contains(node.0) {
                    // If removed
                    return;
                }

                let mut pins_rect = inputs_rect;

                // Show body if there's one.
                if viewer.has_body(&snarl.nodes.get(node.0).unwrap().value) {
                    let body_rect = payload_rect.intersect(Rect::everything_below(next_y));

                    let r = draw_body(
                        snarl,
                        viewer,
                        node,
                        &inputs,
                        &outputs,
                        ui,
                        body_rect,
                        payload_clip_rect,
                        snarl_state,
                    );

                    let body_rect = r.final_rect;

                    new_pins_size.x = f32::max(new_pins_size.x, body_rect.width());
                    new_pins_size.y += body_rect.height() + ui.spacing().item_spacing.y;

                    if !snarl.nodes.contains(node.0) {
                        // If removed
                        return;
                    }

                    pins_rect = pins_rect.union(body_rect);
                    next_y = body_rect.bottom() + ui.spacing().item_spacing.y;
                }

                // Show output pins.

                let outputs_rect = payload_rect.intersect(Rect::everything_below(next_y));

                let r = draw_outputs(
                    snarl,
                    viewer,
                    node,
                    &outputs,
                    pin_size,
                    style,
                    ui,
                    outputs_rect,
                    payload_clip_rect,
                    output_x,
                    node_rect.min.y,
                    node_rect.min.y + node_state.header_height(),
                    output_spacing,
                    snarl_state,
                    modifiers,
                    output_positions,
                    node_layout.output_heights(&node_state),
                    view_ids,
                );

                let new_output_heights = r.new_heights;

                drag_released |= r.drag_released;

                if r.pin_hovered.is_some() {
                    pin_hovered = r.pin_hovered;
                }

                let outputs_rect = r.final_rect;

                if !snarl.nodes.contains(node.0) {
                    // If removed
                    return;
                }

                node_state.set_input_heights(new_input_heights);
                node_state.set_output_heights(new_output_heights);

                new_pins_size.x = f32::max(new_pins_size.x, outputs_rect.width());
                new_pins_size.y += outputs_rect.height() + ui.spacing().item_spacing.y;

                pins_rect = pins_rect.union(outputs_rect);

                pins_rect
            }
            NodeLayoutKind::FlippedSandwich => {
                // Show input pins.

                let outputs_rect = payload_rect;
                let r = draw_outputs(
                    snarl,
                    viewer,
                    node,
                    &outputs,
                    pin_size,
                    style,
                    ui,
                    outputs_rect,
                    payload_clip_rect,
                    output_x,
                    node_rect.min.y,
                    node_rect.min.y + node_state.header_height(),
                    output_spacing,
                    snarl_state,
                    modifiers,
                    output_positions,
                    node_layout.output_heights(&node_state),
                    view_ids,
                );

                let new_output_heights = r.new_heights;

                drag_released |= r.drag_released;

                if r.pin_hovered.is_some() {
                    pin_hovered = r.pin_hovered;
                }

                let outputs_rect = r.final_rect;

                new_pins_size = outputs_rect.size();

                let mut next_y = outputs_rect.bottom() + ui.spacing().item_spacing.y;

                if !snarl.nodes.contains(node.0) {
                    // If removed
                    return;
                }

                let mut pins_rect = outputs_rect;

                // Show body if there's one.
                if viewer.has_body(&snarl.nodes.get(node.0).unwrap().value) {
                    let body_rect = payload_rect.intersect(Rect::everything_below(next_y));

                    let r = draw_body(
                        snarl,
                        viewer,
                        node,
                        &inputs,
                        &outputs,
                        ui,
                        body_rect,
                        payload_clip_rect,
                        snarl_state,
                    );

                    let body_rect = r.final_rect;

                    new_pins_size.x = f32::max(new_pins_size.x, body_rect.width());
                    new_pins_size.y += body_rect.height() + ui.spacing().item_spacing.y;

                    if !snarl.nodes.contains(node.0) {
                        // If removed
                        return;
                    }

                    pins_rect = pins_rect.union(body_rect);
                    next_y = body_rect.bottom() + ui.spacing().item_spacing.y;
                }

                // Show output pins.

                let inputs_rect = payload_rect.intersect(Rect::everything_below(next_y));

                let r = draw_inputs(
                    snarl,
                    viewer,
                    node,
                    &inputs,
                    pin_size,
                    style,
                    ui,
                    inputs_rect,
                    payload_clip_rect,
                    input_x,
                    node_rect.min.y,
                    node_rect.min.y + node_state.header_height(),
                    input_spacing,
                    snarl_state,
                    modifiers,
                    input_positions,
                    node_layout.input_heights(&node_state),
                    view_ids,
                );

                let new_input_heights = r.new_heights;

                drag_released |= r.drag_released;

                if r.pin_hovered.is_some() {
                    pin_hovered = r.pin_hovered;
                }

                let inputs_rect = r.final_rect;

                if !snarl.nodes.contains(node.0) {
                    // If removed
                    return;
                }

                node_state.set_input_heights(new_input_heights);
                node_state.set_output_heights(new_output_heights);

                new_pins_size.x = f32::max(new_pins_size.x, inputs_rect.width());
                new_pins_size.y += inputs_rect.height() + ui.spacing().item_spacing.y;

                pins_rect = pins_rect.union(inputs_rect);

                pins_rect
            }
        };

        if viewer.has_footer(&snarl.nodes[node.0].value) {
            let footer_rect = Rect::from_min_max(
                pos2(
                    node_rect.left(),
                    pins_rect.bottom() + ui.spacing().item_spacing.y,
                ),
                pos2(node_rect.right(), node_rect.bottom()),
            );

            let mut footer_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(footer_rect.round_ui())
                    .layout(Layout::left_to_right(Align::Min))
                    .id_salt("footer"),
            );
            footer_ui.shrink_clip_rect(payload_clip_rect);

            viewer.show_footer(node, &inputs, &outputs, &mut footer_ui, snarl);

            let final_rect = footer_ui.min_rect();
            ui.expand_to_include_rect(final_rect.intersect(payload_clip_rect));
            let footer_size = final_rect.size();

            new_pins_size.x = f32::max(new_pins_size.x, footer_size.x);
            new_pins_size.y += footer_size.y + ui.spacing().item_spacing.y;

            if !snarl.nodes.contains(node.0) {
                // If removed
                return;
            }
        }

        // Render header frame.
        let mut header_rect = Rect::NAN;

        let mut header_frame_rect = Rect::NAN; //node_rect + header_frame.total_margin();

        // Show node's header
        let header_ui: &mut Ui = &mut ui.new_child(
            UiBuilder::new()
                .max_rect(node_rect.round_ui() + header_frame.total_margin())
                .layout(Layout::top_down(Align::Center))
                .id_salt("header"),
        );

        header_frame.show(header_ui, |ui: &mut Ui| {
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                if style.get_collapsible() {
                    let (_, r) = ui.allocate_exact_size(
                        vec2(ui.spacing().icon_width, ui.spacing().icon_width),
                        Sense::click(),
                    );
                    paint_default_icon(ui, openness, &r);

                    if r.clicked_by(PointerButton::Primary) {
                        // Toggle node's openness.
                        snarl.open_node(node, !open);
                    }
                }

                ui.allocate_exact_size(header_drag_space, Sense::hover());

                viewer.show_header(node, &inputs, &outputs, ui, snarl);

                header_rect = ui.min_rect();
            });

            header_frame_rect = header_rect + header_frame.total_margin();

            ui.advance_cursor_after_rect(Rect::from_min_max(
                header_rect.min,
                pos2(
                    f32::max(header_rect.max.x, node_rect.max.x),
                    header_rect.min.y,
                ),
            ));
        });

        ui.expand_to_include_rect(header_rect);
        let header_size = header_rect.size();
        node_state.set_header_height(header_size.y);

        node_state.set_size(vec2(
            f32::max(header_size.x, new_pins_size.x),
            header_size.y
                + header_frame.total_margin().bottom
                + ui.spacing().item_spacing.y
                + new_pins_size.y,
        ));
    });

    if !snarl.nodes.contains(node.0) {
        ui.ctx().request_repaint();
        node_state.clear(ui.ctx());
        // If removed
        return None;
    }

    viewer.final_node_rect(node, r.response.rect, ui, snarl);

    let remeasured = node_state.is_dirty();
    node_state.store(ui.ctx());
    Some(DrawNodeResponse {
        node_moved,
        node_to_top,
        drag_released,
        pin_hovered,
        final_rect: r.response.rect,
        pos,
        open,
        openness,
        remeasured,
    })
}

const fn mix_colors(a: Color32, b: Color32) -> Color32 {
    #![allow(clippy::cast_possible_truncation)]

    Color32::from_rgba_premultiplied(
        u8::midpoint(a.r(), b.r()),
        u8::midpoint(a.g(), b.g()),
        u8::midpoint(a.b(), b.b()),
        u8::midpoint(a.a(), b.a()),
    )
}

// fn mix_colors(mut colors: impl Iterator<Item = Color32>) -> Option<Color32> {
//     let color = colors.next()?;

//     let mut r = color.r() as u32;
//     let mut g = color.g() as u32;
//     let mut b = color.b() as u32;
//     let mut a = color.a() as u32;
//     let mut w = 1;

//     for c in colors {
//         r += c.r() as u32;
//         g += c.g() as u32;
//         b += c.b() as u32;
//         a += c.a() as u32;
//         w += 1;
//     }

//     Some(Color32::from_rgba_premultiplied(
//         (r / w) as u8,
//         (g / w) as u8,
//         (b / w) as u8,
//         (a / w) as u8,
//     ))
// }

// fn mix_sizes(mut sizes: impl Iterator<Item = f32>) -> Option<f32> {
//     let mut size = sizes.next()?;
//     let mut w = 1;

//     for s in sizes {
//         size += s;
//         w += 1;
//     }

//     Some(size / w as f32)
// }

// fn mix_strokes(mut strokes: impl Iterator<Item = Stroke>) -> Option<Stroke> {
//     let stoke = strokes.next()?;

//     let mut width = stoke.width;
//     let mut r = stoke.color.r() as u32;
//     let mut g = stoke.color.g() as u32;
//     let mut b = stoke.color.b() as u32;
//     let mut a = stoke.color.a() as u32;

//     let mut w = 1;

//     for s in strokes {
//         width += s.width;
//         r += s.color.r() as u32;
//         g += s.color.g() as u32;
//         b += s.color.b() as u32;
//         a += s.color.a() as u32;
//         w += 1;
//     }

//     Some(Stroke {
//         width: width / w as f32,
//         color: Color32::from_rgba_premultiplied(
//             (r / w) as u8,
//             (g / w) as u8,
//             (b / w) as u8,
//             (a / w) as u8,
//         ),
//     })
// }

impl<T> Snarl<T> {
    /// Render [`Snarl`] using given viewer and style into the [`Ui`].
    #[inline]
    pub fn show<V>(
        &mut self,
        viewer: &mut V,
        style: &SnarlStyle,
        id_salt: impl egui::AsIdSalt,
        ui: &mut Ui,
    ) where
        V: SnarlViewer<T>,
    {
        show_snarl(
            ui.make_persistent_id(id_salt),
            *style,
            Vec2::ZERO,
            Vec2::INFINITY,
            self,
            viewer,
            ui,
        );
    }
}

#[inline]
fn clamp_scale(to_global: &mut TSTransform, min_scale: f32, max_scale: f32, ui_rect: Rect) {
    if to_global.scaling >= min_scale && to_global.scaling <= max_scale {
        return;
    }

    let new_scaling = to_global.scaling.clamp(min_scale, max_scale);
    *to_global = scale_transform_around(to_global, new_scaling, ui_rect.center());
}

#[inline]
#[must_use]
fn transform_matching_points(from: Pos2, to: Pos2, scaling: f32) -> TSTransform {
    TSTransform {
        scaling,
        translation: to.to_vec2() - from.to_vec2() * scaling,
    }
}

#[inline]
#[must_use]
fn scale_transform_around(transform: &TSTransform, scaling: f32, point: Pos2) -> TSTransform {
    let from = (point - transform.translation) / transform.scaling;
    transform_matching_points(from, point, scaling)
}

#[test]
const fn snarl_style_is_send_sync() {
    const fn is_send_sync<T: Send + Sync>() {}
    is_send_sync::<SnarlStyle>();
}
