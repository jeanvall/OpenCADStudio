//! The Total Station Editor of the Survey Data panel (#4613): every station
//! setup of the job as a block, as a field book reads: the setup with its
//! instrument height, the station's and the backsights' coordinates, then
//! the observations with their circle readings, distance, target height
//! and prism constant. The instrument heights, target heights and prism
//! constants can be changed; OK puts them in the job's edits file (the
//! controller file is never changed) and moves the points reduced from the
//! shots changed, as one undo step. Cancel leaves everything as it was.

use std::collections::BTreeMap;

use crate::ui::dock::{Chrome, PanelId};
use crate::ui::kit;
use crate::ui::message::Message;
use crate::ui::window::survey_data::{SurveyData, SurveyDataMsg};
use iced::widget::{column, container, row, scrollable, text_input, Space};
use iced::{Element, Length};
use ocs_survey::edits::Edits;
use ocs_survey::observations::Observations;
use ocs_survey::tree::{dms, Node, NodeKind};

/// A value the editor can change.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cell {
    /// The instrument height of a setup, by its station record id.
    InstrumentHeight(String),
    /// The target height of a shot, by its record id.
    TargetHeight(String),
    /// The prism constant of a shot, by its record id (typed in mm).
    PrismConstant(String),
}

/// The editor's state: open or not, and the values typed and not yet put
/// in the edits file by OK.
#[derive(Debug, Default)]
pub struct TsEditor {
    pub open: bool,
    pub typed: BTreeMap<Cell, String>,
    /// Why OK did not go through.
    pub note: Option<String>,
}

fn msg(m: SurveyDataMsg) -> Message {
    Message::SurveyData(m)
}

/// The value of `cell` the job has now: the edit, or the one measured.
/// Heights in metres, a prism constant in metres.
pub fn current(obs: &Observations, edits: &Edits, cell: &Cell) -> Option<f64> {
    match cell {
        Cell::InstrumentHeight(id) => edits
            .instrument_heights
            .get(id)
            .copied()
            .or_else(|| obs.stations.get(id).map(|s| s.instrument_height)),
        Cell::TargetHeight(r) => edits
            .target_heights
            .get(r)
            .copied()
            .or_else(|| target_of(obs, r).map(|t| t.height)),
        Cell::PrismConstant(r) => edits
            .prism_constants
            .get(r)
            .copied()
            .or_else(|| target_of(obs, r).map(|t| t.prism_constant)),
    }
}

/// The value of `cell` as measured in the field.
pub fn measured(obs: &Observations, cell: &Cell) -> Option<f64> {
    current(obs, &Edits::default(), cell)
}

fn target_of<'a>(
    obs: &'a Observations,
    record: &str,
) -> Option<&'a ocs_survey::observations::Target> {
    let o = obs.observations.iter().find(|o| o.record_id == record)?;
    let ocs_survey::observations::Measurement::TotalStation(s) = &o.measurement else {
        return None;
    };
    obs.targets.get(s.target_id.as_deref()?)
}

/// A cell's value as the editor shows it.
pub fn shown(value: f64, cell: &Cell) -> String {
    match cell {
        Cell::PrismConstant(_) => format!("{:.1}", value * 1000.0),
        _ => format!("{value:.3}"),
    }
}

/// A typed value of `cell` in metres, or None when it is not a number.
pub fn parse(text: &str, cell: &Cell) -> Option<f64> {
    let v: f64 = text.trim().parse().ok().filter(|v: &f64| v.is_finite())?;
    match cell {
        Cell::PrismConstant(_) if v.abs() < 1000.0 => Some(v / 1000.0),
        Cell::PrismConstant(_) => None,
        _ if v.abs() < 1000.0 => Some(v),
        _ => None,
    }
}

/// The observation rows of setup node `setup`, in field order: its
/// backsights' shots first, then the rest, a face shot after its mean
/// (true for those).
pub fn setup_rows(setup: &Node) -> Vec<(&Node, bool)> {
    fn push<'a>(n: &'a Node, out: &mut Vec<(&'a Node, bool)>) {
        match n.kind {
            NodeKind::Backsight => n.children.iter().for_each(|c| push(c, out)),
            NodeKind::MeanShot => {
                out.push((n, false));
                out.extend(n.children.iter().map(|c| (c, true)));
            }
            NodeKind::Shot | NodeKind::BacksightShot => out.push((n, false)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    setup.children.iter().for_each(|c| push(c, &mut out));
    out
}

/// Column widths of the observation table.
const W_POINT: f32 = 150.0;
const W_FACE: f32 = 52.0;
const W_ANGLE: f32 = 104.0;
const W_DIST: f32 = 84.0;
const W_EDIT: f32 = 92.0;
const W_PRISM: f32 = 110.0;
const W_CODE: f32 = 120.0;
/// Column widths of the setup and coordinate lines.
const W_COORD: f32 = 112.0;

fn cell_text<'a>(value: impl Into<String>, width: f32, muted: bool) -> Element<'a, Message> {
    container(kit::value_text(value.into(), muted))
        .width(Length::Fixed(width))
        .padding(iced::Padding::ZERO.left(4.0))
        .into()
}

fn head<'a>(value: impl Into<String>, width: f32) -> Element<'a, Message> {
    container(kit::name_text(value.into()))
        .width(Length::Fixed(width))
        .padding(iced::Padding::ZERO.left(4.0))
        .into()
}

/// The box of an editable value: what was typed, or the job's value.
fn edit_box<'a>(
    state: &'a SurveyData,
    obs: &Observations,
    cell: Cell,
    width: f32,
) -> Element<'a, Message> {
    let value = match state.editor.typed.get(&cell) {
        Some(t) => t.clone(),
        None => current(obs, &state.edits, &cell).map_or(String::new(), |v| shown(v, &cell)),
    };
    let field = text_input("", &value)
        .on_input(move |t| msg(SurveyDataMsg::EditorInput(cell.clone(), t)))
        .size(crate::ui::style::text::UI)
        .padding(kit::BOX_PAD)
        .width(Length::Fixed(width - 4.0))
        .style(kit::combo_style);
    container(field)
        .width(Length::Fixed(width))
        .padding(iced::Padding::ZERO.left(2.0).right(2.0))
        .into()
}

/// A coordinate line: point name, E, N, elevation, code.
fn coordinate_line<'a>(state: &'a SurveyData, name: &str) -> Element<'a, Message> {
    let point = state
        .job
        .as_ref()
        .and_then(|j| j.points.iter().rev().find(|p| p.name == name));
    let mut r = row![cell_text(name.to_string(), W_POINT, false)];
    match point {
        Some(p) => {
            r = r
                .push(cell_text(format!("{:.3}", p.east), W_COORD, false))
                .push(cell_text(format!("{:.3}", p.north), W_COORD, false))
                .push(cell_text(
                    p.elevation.map_or("-".into(), |z| format!("{z:.3}")),
                    W_COORD,
                    false,
                ))
                .push(cell_text(p.code.clone(), W_CODE, false));
        }
        None => {
            r = r.push(cell_text(
                crate::t!("not in the job").into_owned(),
                W_COORD * 3.0,
                true,
            ))
        }
    }
    r.into()
}

fn coordinate_head<'a>(title: String) -> Element<'a, Message> {
    row![
        head(title, W_POINT),
        head(crate::t!("Easting").into_owned(), W_COORD),
        head(crate::t!("Northing").into_owned(), W_COORD),
        head(crate::t!("Elevation").into_owned(), W_COORD),
        head(crate::t!("Code").into_owned(), W_CODE),
    ]
    .into()
}

/// One setup's block.
fn setup_block<'a>(
    state: &'a SurveyData,
    obs: &'a Observations,
    setup: &'a Node,
) -> Element<'a, Message> {
    let id = setup.key.trim_start_matches('s').to_string();
    let station = obs.stations.get(&id);
    let kind = station
        .and_then(|s| s.kind.clone())
        .map_or_else(|| crate::t!("Station setup").into_owned(), |k| words(&k));
    let instrument = station
        .and_then(|s| s.instrument_id.as_deref())
        .and_then(|i| obs.instruments.get(i))
        .map(|i| {
            [i.model.clone(), i.serial.clone()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let mut lines: Vec<Element<'a, Message>> = vec![
        kit::form::section(setup.name.clone()),
        row![
            head(crate::t!("Setup type").into_owned(), W_POINT),
            head(crate::t!("Instrument").into_owned(), W_COORD * 2.0),
            head(crate::t!("Instrument height").into_owned(), W_EDIT + 40.0),
        ]
        .into(),
        row![
            cell_text(kind, W_POINT, false),
            cell_text(instrument, W_COORD * 2.0, false),
            edit_box(state, obs, Cell::InstrumentHeight(id.clone()), W_EDIT),
        ]
        .into(),
        Space::new().height(6).into(),
        coordinate_head(crate::t!("Station").into_owned()),
        coordinate_line(state, &setup.name),
    ];
    let backsights: Vec<&Node> = setup
        .children
        .iter()
        .filter(|c| c.kind == NodeKind::Backsight)
        .collect();
    if !backsights.is_empty() {
        lines.push(Space::new().height(6).into());
        lines.push(coordinate_head(crate::t!("Backsight").into_owned()));
        for b in backsights {
            lines.push(coordinate_line(state, &b.name));
        }
    }
    lines.push(Space::new().height(6).into());
    lines.push(
        row![
            head(crate::t!("Point").into_owned(), W_POINT),
            head(crate::t!("Face").into_owned(), W_FACE),
            head(crate::t!("H circle").into_owned(), W_ANGLE),
            head(crate::t!("V circle").into_owned(), W_ANGLE),
            head(crate::t!("Slope").into_owned(), W_DIST),
            head(crate::t!("Target height").into_owned(), W_EDIT),
            head(crate::t!("Prism constant (mm)").into_owned(), W_EDIT + 40.0),
            head(crate::t!("Prism").into_owned(), W_PRISM),
            head(crate::t!("Code").into_owned(), W_CODE),
        ]
        .into(),
    );
    for (n, face) in setup_rows(setup) {
        let (Some(shot), Some(record)) = (&n.shot, &n.record_id) else {
            continue;
        };
        let face_text = if shot.mean_of.is_some() {
            crate::t!("Mean").into_owned()
        } else if shot.vertical_circle > 180.0 {
            "F2".into()
        } else {
            "F1".into()
        };
        let prism = shot
            .target_id
            .as_deref()
            .and_then(|t| obs.targets.get(t))
            .and_then(|t| t.prism_type.clone())
            .map(|p| words(&p))
            .unwrap_or_default();
        let name = if face {
            format!("    {}", n.name)
        } else {
            n.name.clone()
        };
        lines.push(
            row![
                cell_text(name, W_POINT, n.deleted),
                cell_text(face_text, W_FACE, n.deleted),
                cell_text(dms(shot.horizontal_circle), W_ANGLE, n.deleted),
                cell_text(dms(shot.vertical_circle), W_ANGLE, n.deleted),
                cell_text(
                    shot.slope_distance
                        .map_or("-".into(), |d| format!("{d:.4}")),
                    W_DIST,
                    n.deleted
                ),
                edit_box(state, obs, Cell::TargetHeight(record.clone()), W_EDIT),
                edit_box(state, obs, Cell::PrismConstant(record.clone()), W_EDIT),
                Space::new().width(40),
                cell_text(prism, W_PRISM, n.deleted),
                cell_text(n.code.clone(), W_CODE, n.deleted),
            ]
            .into(),
        );
    }
    lines.push(Space::new().height(12).into());
    column(lines).spacing(1).into()
}

/// "MeanTurnedAngle" → "Mean turned angle".
fn words(camel: &str) -> String {
    let mut out = String::new();
    for (i, c) in camel.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The width the editor's widest line needs.
pub const CONTENT_WIDTH: f32 =
    W_POINT + W_FACE + 2.0 * W_ANGLE + W_DIST + 2.0 * W_EDIT + 40.0 + W_PRISM + W_CODE + 24.0;

pub fn view<'a>(state: &'a SurveyData, width: f32, chrome: Chrome) -> Element<'a, Message> {
    let title = match &state.path {
        Some(p) => crate::tf!(
            "Total Station Editor - {}",
            p.file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned())
        )
        .into_owned(),
        None => crate::t!("Total Station Editor").into_owned(),
    };
    let title_bar = crate::ui::dock::title_bar(PanelId::TotalStationEditor, title, chrome);
    let (Some(tree), Some(obs)) = (&state.tree, &state.observations) else {
        let body = column![kit::tree_row(crate::t!("No job open").into_owned())
            .muted(true)
            .view()];
        return kit::palette(title_bar, body, width);
    };
    let mut blocks: Vec<Element<'a, Message>> = Vec::new();
    for group in tree.groups.iter().filter(|g| g.kind == NodeKind::Setups) {
        for setup in &group.children {
            blocks.push(setup_block(state, obs, setup));
        }
    }
    if blocks.is_empty() {
        blocks.push(kit::value_text(
            crate::t!("The job has no total station setups.").into_owned(),
            true,
        ));
    }
    let table = scrollable(
        container(column(blocks))
            .width(Length::Fixed(CONTENT_WIDTH))
            .padding(8),
    )
    .direction(scrollable::Direction::Both {
        vertical: scrollable::Scrollbar::new(),
        horizontal: scrollable::Scrollbar::new(),
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .style(kit::scroll_style);
    let mut foot: Vec<Element<'a, Message>> = Vec::new();
    if let Some(note) = &state.editor.note {
        foot.push(kit::value_text(note.clone(), false));
    }
    foot.push(kit::form::footer(vec![
        kit::form::button(crate::t!("OK").into_owned(), msg(SurveyDataMsg::EditorOk)),
        kit::form::button(
            crate::t!("Cancel").into_owned(),
            msg(SurveyDataMsg::EditorCancel),
        ),
    ]));
    let body = column![table, column(foot).spacing(2)];
    kit::palette(title_bar, body, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_values_read_in_metres_and_prism_constants_in_millimetres() {
        let t = Cell::TargetHeight("28".into());
        let p = Cell::PrismConstant("28".into());
        assert_eq!(parse(" 1.8 ", &t), Some(1.8));
        assert_eq!(parse("-17.5", &p), Some(-0.0175));
        assert_eq!(parse("x", &t), None);
        assert_eq!(parse("5000", &t), None);
        assert_eq!(shown(-0.035, &p), "-35.0");
        assert_eq!(shown(1.6, &t), "1.600");
    }

    #[test]
    fn a_setup_lists_its_backsight_shots_first_and_faces_after_their_mean() {
        let text = include_str!("../../../../ocs_survey/tests/data/synthetic_raw.jxl");
        let job = ocs_survey::jobxml::read(text).unwrap();
        let obs = ocs_survey::jobxml::read_observations(text).unwrap();
        let tree = ocs_survey::tree::build(&job, &obs);
        let setup = &tree.groups[0].children[0];
        let rows: Vec<(String, bool)> = setup_rows(setup)
            .into_iter()
            .map(|(n, face)| (n.name.clone(), face))
            .collect();
        assert_eq!(rows.first(), Some(&("BS1".to_string(), false)));
        assert!(rows.iter().any(|(n, face)| n == "T3" && *face));
        // The measured values, the edits over them.
        let mut edits = Edits::default();
        let ih = Cell::InstrumentHeight("00000024".into());
        assert_eq!(current(&obs, &edits, &ih), Some(1.55));
        edits.instrument_heights.insert("00000024".into(), 1.6);
        assert_eq!(current(&obs, &edits, &ih), Some(1.6));
        assert_eq!(measured(&obs, &ih), Some(1.55));
    }
}
