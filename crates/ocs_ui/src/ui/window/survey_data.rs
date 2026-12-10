//! Survey Data (SURVEYDATA): the raw data of a controller job as a field
//! book tree (#4613). Total station setups come first, each with its
//! backsight and then its shots in the order they were measured, the two
//! faces of a measurement under their mean; then the GNSS bases with their
//! vectors, then the points that were keyed in. Each row shows how far its
//! recomputation lands from the controller's coordinates.
//!
//! Pressing a row shows every raw value of it below the tree; a shot's
//! target height can be edited there. The edit goes to the job's edits
//! file beside the controller file (which is never changed) and moves the
//! point in the drawing. A double-click zooms to the point.

use std::collections::HashSet;
use std::path::PathBuf;

use crate::ui::dock::PanelId;
use crate::ui::kit;
use crate::ui::message::Message;
use iced::widget::{column, container, text_input};
use iced::{Element, Length};
use ocs_survey::edits::Edits;
use ocs_survey::observations::Observations;
use ocs_survey::tree::{JobTree, Node, NodeKind};
use ocs_survey::SurveyJob;

/// A residual (metres) at or above which a row is flagged.
pub const FLAG_AT: f64 = 0.005;

/// What the panel holds: the job, as read, and how it is shown.
#[derive(Debug, Default)]
pub struct SurveyData {
    pub open: bool,
    /// The controller file shown.
    pub path: Option<PathBuf>,
    pub job: Option<SurveyJob>,
    pub observations: Option<Observations>,
    pub edits: Edits,
    pub tree: Option<JobTree>,
    /// The rows folded open, by key.
    pub unfolded: HashSet<String>,
    /// The row pressed last, by key.
    pub selected: Option<String>,
    /// The target height box of the selected row.
    pub height_text: String,
    /// A note under the tree (an edit applied, a refusal).
    pub note: Option<String>,
}

impl SurveyData {
    /// Shows `job` read from `path`, folded to its setups and bases.
    pub fn show_job(
        &mut self,
        path: PathBuf,
        job: SurveyJob,
        observations: Observations,
        edits: Edits,
    ) {
        let tree = ocs_survey::tree::build_with(&job, &observations, &edits);
        self.unfolded = tree.groups.iter().map(|g| g.key.clone()).collect();
        self.selected = None;
        self.height_text.clear();
        self.note = None;
        self.tree = Some(tree);
        self.path = Some(path);
        self.job = Some(job);
        self.observations = Some(observations);
        self.edits = edits;
    }

    /// Builds the tree again after an edit, keeping what is open.
    pub fn rebuild(&mut self) {
        if let (Some(job), Some(obs)) = (&self.job, &self.observations) {
            self.tree = Some(ocs_survey::tree::build_with(job, obs, &self.edits));
        }
    }

    /// The selected row.
    pub fn selected_node(&self) -> Option<&Node> {
        self.tree.as_ref()?.find(self.selected.as_deref()?)
    }
}

#[derive(Debug, Clone)]
pub enum SurveyDataMsg {
    /// Fold a row open or closed.
    Toggle(String),
    /// Show a row's raw values.
    Select(String),
    /// Zoom to a row's point.
    Zoom(String),
    /// The target height box changed.
    HeightInput(String),
    /// Apply the target height in the box to the selected shot.
    HeightApply,
    /// Put the selected shot back to the target height measured.
    HeightRevert,
}

fn msg(m: SurveyDataMsg) -> Message {
    Message::SurveyData(m)
}

/// A residual in millimetres, to show at a row's end.
pub fn residual_text(metres: f64) -> String {
    let mm = metres * 1000.0;
    if mm < 0.05 {
        "0.0 mm".into()
    } else if mm < 10.0 {
        format!("{mm:.1} mm")
    } else {
        format!("{mm:.0} mm")
    }
}

/// A row's label: the heading's name and count, or the record's name and
/// code.
fn label(n: &Node) -> String {
    match n.kind {
        NodeKind::Setups => crate::tf!("Station setups ({})", n.children.len()).into_owned(),
        NodeKind::GnssBases => crate::tf!("GNSS bases ({})", n.children.len()).into_owned(),
        NodeKind::OtherPoints => {
            crate::tf!("Keyed in, copied and other points ({})", n.children.len()).into_owned()
        }
        NodeKind::Backsight => crate::tf!("Backsight {}", n.name).into_owned(),
        // Setups of one station read apart by their height and type.
        NodeKind::Setup | NodeKind::Base if !n.detail.is_empty() => {
            format!("{}  {}", n.name, n.detail)
        }
        NodeKind::MeanShot => {
            let faces = n.children.len();
            let name = if n.code.is_empty() {
                n.name.clone()
            } else {
                format!("{}  {}", n.name, n.code)
            };
            crate::tf!("{} (mean of {} faces)", name, faces).into_owned()
        }
        _ => {
            let mut text = if n.code.is_empty() {
                n.name.clone()
            } else {
                format!("{}  {}", n.name, n.code)
            };
            // The faces of a two-face measurement read apart.
            if let Some(shot) = n.shot.as_ref().filter(|s| s.mean_of.is_none()) {
                text.push_str(if shot.vertical_circle > 180.0 {
                    "  F2"
                } else {
                    "  F1"
                });
            }
            text
        }
    }
}

/// The rows shown: every row whose parents are all folded open.
fn rows<'a>(
    nodes: &'a [Node],
    state: &SurveyData,
    depth: u16,
    out: &mut Vec<Element<'a, Message>>,
) {
    for n in nodes {
        let open = state.unfolded.contains(&n.key);
        let mut r = kit::tree_row(label(n)).depth(depth);
        r = if n.children.is_empty() {
            r.caret_room()
        } else {
            r.fold(open, msg(SurveyDataMsg::Toggle(n.key.clone())))
        };
        let worst = if n.kind.is_heading() || !n.children.is_empty() && n.residual.is_none() {
            n.worst()
        } else {
            n.residual
        };
        let mut trailing = Vec::new();
        if n.edited {
            trailing.push(crate::t!("edited").into_owned());
        }
        if n.deleted {
            trailing.push(crate::t!("deleted").into_owned());
        }
        if let Some(w) = worst {
            let flag = if w >= FLAG_AT && !n.deleted {
                "⚠ "
            } else {
                ""
            };
            trailing.push(format!("{flag}{}", residual_text(w)));
        }
        if !trailing.is_empty() {
            r = r.trailing(kit::value_text(
                trailing.join("  "),
                worst.is_none_or(|w| w < FLAG_AT) || n.deleted,
            ));
        }
        let pressable = !n.kind.is_heading();
        if pressable {
            r = r
                .on_press(msg(SurveyDataMsg::Select(n.key.clone())))
                .on_double_click(msg(SurveyDataMsg::Zoom(n.key.clone())));
        } else {
            r = r.on_press(msg(SurveyDataMsg::Toggle(n.key.clone())));
        }
        out.push(
            r.selected(state.selected.as_deref() == Some(n.key.as_str()))
                .muted(n.deleted)
                .view(),
        );
        if open {
            rows(&n.children, state, depth + 1, out);
        }
    }
}

/// The raw values of the selected row, with the target height box.
fn details<'a>(state: &'a SurveyData, n: &'a Node) -> Element<'a, Message> {
    let mut lines: Vec<Element<'a, Message>> = vec![kit::form::section(label(n))];
    if !n.detail.is_empty() {
        lines.push(
            container(kit::value_text(n.detail.clone(), true))
                .padding(iced::Padding::ZERO.left(8.0))
                .into(),
        );
    }
    for (name, value) in &n.fields {
        lines.push(kit::row_view(
            kit::name_text(name.clone()),
            kit::value_text(value.clone(), false),
            false,
            None,
        ));
    }
    if let Some(r) = n.residual {
        lines.push(kit::row_view(
            kit::name_text(crate::t!("Difference").into_owned()),
            kit::value_text(residual_text(r), false),
            false,
            None,
        ));
    }
    let editable = n.target_height.is_some()
        && matches!(
            n.kind,
            NodeKind::Shot | NodeKind::BacksightShot | NodeKind::MeanShot
        );
    if editable {
        let field = text_input("", &state.height_text)
            .on_input(|t| msg(SurveyDataMsg::HeightInput(t)))
            .on_submit(msg(SurveyDataMsg::HeightApply))
            .size(crate::ui::style::text::UI)
            .padding(kit::BOX_PAD)
            .width(Length::Fill)
            .style(kit::combo_style);
        lines.push(kit::form::row(
            crate::t!("Target height").into_owned(),
            field.into(),
        ));
        let mut buttons = vec![kit::form::button(
            crate::t!("Apply").into_owned(),
            msg(SurveyDataMsg::HeightApply),
        )];
        if n.edited || n.children.iter().any(|c| c.edited) {
            buttons.push(kit::form::button(
                crate::t!("Measured height").into_owned(),
                msg(SurveyDataMsg::HeightRevert),
            ));
        }
        lines.push(kit::form::footer(buttons));
    }
    if n.at.is_some() {
        lines.push(kit::form::footer(vec![kit::form::button(
            crate::t!("Zoom to").into_owned(),
            msg(SurveyDataMsg::Zoom(n.key.clone())),
        )]));
    }
    kit::scroll_area(column(lines).spacing(2))
}

pub fn view<'a>(
    state: &'a SurveyData,
    width: f32,
    chrome: crate::ui::dock::Chrome,
) -> Element<'a, Message> {
    let title_bar = crate::ui::dock::title_bar(
        PanelId::SurveyData,
        crate::t!("Survey Data").into_owned(),
        chrome,
    );
    let Some(tree) = &state.tree else {
        let body = column![
            kit::tree_row(crate::t!("No job open").into_owned())
                .muted(true)
                .view(),
            kit::form::footer(vec![kit::form::button(
                crate::t!("Open JobXML...").into_owned(),
                Message::Command("SURVEYDATA".into()),
            )]),
        ];
        return kit::palette(title_bar, body, width);
    };
    let mut summary = vec![tree.name.clone()];
    if !tree.coordinate_system.is_empty() {
        summary.push(tree.coordinate_system.clone());
    }
    let checked = match tree.worst() {
        Some(w) => crate::tf!(
            "{} recomputed, largest difference {}",
            tree.checked,
            residual_text(w)
        )
        .into_owned(),
        None => crate::tf!("{} recomputed", tree.checked).into_owned(),
    };
    let mut head = column![
        kit::value_text(summary.join(" · "), false),
        kit::value_text(checked, true),
    ]
    .spacing(2);
    if !tree.not_checked.is_empty() {
        head = head.push(kit::value_text(
            crate::tf!(
                "{} not recomputed: {}",
                tree.not_checked.len(),
                tree.not_checked[0].1
            )
            .into_owned(),
            true,
        ));
    }
    if let Some(note) = &state.note {
        head = head.push(kit::value_text(note.clone(), false));
    }
    let mut lines = Vec::new();
    rows(&tree.groups, state, 0, &mut lines);
    let tree_view = container(kit::scroll_area(column(lines))).height(Length::FillPortion(3));
    let mut body = column![kit::band(head), tree_view];
    if let Some(n) = state.selected_node() {
        body = body.push(container(details(state, n)).height(Length::FillPortion(2)));
    }
    kit::palette(title_bar, body, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn residuals_read_in_millimetres() {
        assert_eq!(residual_text(0.00001), "0.0 mm");
        assert_eq!(residual_text(0.00074), "0.7 mm");
        assert_eq!(residual_text(0.0123), "12 mm");
    }

    #[test]
    fn a_job_opens_folded_to_its_headings_and_rows_show_under_open_parents() {
        let text = include_str!("../../../../ocs_survey/tests/data/synthetic_raw.jxl");
        let mut s = SurveyData::default();
        s.show_job(
            "x.jxl".into(),
            ocs_survey::jobxml::read(text).unwrap(),
            ocs_survey::jobxml::read_observations(text).unwrap(),
            Edits::default(),
        );
        let count = |s: &SurveyData| {
            let mut out = Vec::new();
            rows(&s.tree.as_ref().unwrap().groups, s, 0, &mut out);
            out.len()
        };
        // Three headings open: one setup, one base, three keyed-in points.
        assert_eq!(count(&s), 3 + 1 + 1 + 3);
        s.unfolded.insert("s00000024".into());
        // The setup: its backsight and four shot rows.
        assert_eq!(count(&s), 8 + 4);
        s.selected = Some("r00000028".into());
        assert_eq!(s.selected_node().map(|n| n.name.as_str()), Some("T1"));
    }
}
