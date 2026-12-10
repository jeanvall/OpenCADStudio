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
//!
//! The job's own row (the file) has the job's menu on a right-click:
//! select its points in the drawing, the Total Station Editor, expand or
//! collapse all, its properties, close it. Every other row has a short
//! menu: expand or collapse, properties, zoom to and select the point.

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
    /// The file's properties (name, folder, size, dates) and the job's.
    pub file_info: Vec<(String, String)>,
    /// The Total Station Editor.
    pub editor: crate::ui::window::ts_editor::TsEditor,
    /// The geoid grid the heights are recomputed with, and its file.
    pub geoid: Option<std::sync::Arc<ocs_survey::geoid::GeoidGrid>>,
    pub geoid_file: Option<PathBuf>,
    /// Which grid is used, or why none is (shown under the job's line).
    pub geoid_text: Option<String>,
}

/// The key of the job's own row.
pub const JOB_ROW: &str = "job";

impl SurveyData {
    /// Shows `job` read from `path`, folded to its setups and bases.
    pub fn show_job(
        &mut self,
        path: PathBuf,
        job: SurveyJob,
        observations: Observations,
        edits: Edits,
    ) {
        let tree = ocs_survey::tree::build_full(&job, &observations, &edits, self.geoid.as_deref());
        self.unfolded = tree.groups.iter().map(|g| g.key.clone()).collect();
        self.unfolded.insert(JOB_ROW.into());
        self.editor = Default::default();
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
            self.tree = Some(ocs_survey::tree::build_full(
                job,
                obs,
                &self.edits,
                self.geoid.as_deref(),
            ));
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
    /// Fold open (true) or closed a row and every row under it; `None`:
    /// the whole tree.
    FoldAll(Option<String>, bool),
    /// Select in the drawing the point of a row; `None`: every point of
    /// the job (Select Members).
    SelectPoints(Option<String>),
    /// Open the Total Station Editor.
    Editor,
    /// A value typed in the Total Station Editor.
    EditorInput(crate::ui::window::ts_editor::Cell, String),
    /// Put the editor's values in the edits file and move the points.
    EditorOk,
    /// Close the editor, its values left out.
    EditorCancel,
    /// Take the job out of the panel (the file and the drawing stay).
    CloseJob,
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
        let has_point = n.at.is_some();
        let pressable = !n.kind.is_heading();
        if pressable {
            r = r
                .on_press(msg(SurveyDataMsg::Select(n.key.clone())))
                .on_double_click(msg(SurveyDataMsg::Zoom(n.key.clone())));
        } else {
            r = r.on_press(msg(SurveyDataMsg::Toggle(n.key.clone())));
        }
        let row = r
            .selected(state.selected.as_deref() == Some(n.key.as_str()))
            .muted(n.deleted)
            .view();
        let (key, folds, editor) = (
            n.key.clone(),
            !n.children.is_empty(),
            matches!(
                n.kind,
                NodeKind::Setups
                    | NodeKind::Setup
                    | NodeKind::Shot
                    | NodeKind::MeanShot
                    | NodeKind::BacksightShot
            ),
        );
        out.push(
            iced_aw::ContextMenu::new(row, move || {
                row_menu(&key, folds, open, pressable, has_point, editor)
            })
            .into(),
        );
        if open {
            rows(&n.children, state, depth + 1, out);
        }
    }
}

/// The short menu of a tree row.
fn row_menu(
    key: &str,
    folds: bool,
    open: bool,
    pressable: bool,
    has_point: bool,
    editor: bool,
) -> Element<'static, Message> {
    use crate::ui::kit::menu::Item;
    let key = key.to_string();
    let mut items = Vec::new();
    if folds {
        items.push(if open {
            Item::new(
                crate::t!("Collapse").into_owned(),
                msg(SurveyDataMsg::FoldAll(Some(key.clone()), false)),
            )
        } else {
            Item::new(
                crate::t!("Expand").into_owned(),
                msg(SurveyDataMsg::FoldAll(Some(key.clone()), true)),
            )
        });
    }
    if has_point {
        items.push(Item::new(
            crate::t!("Zoom to").into_owned(),
            msg(SurveyDataMsg::Zoom(key.clone())),
        ));
        items.push(Item::new(
            crate::t!("Select point").into_owned(),
            msg(SurveyDataMsg::SelectPoints(Some(key.clone()))),
        ));
    }
    if editor {
        items.push(Item::new(
            crate::t!("Total Station Editor").into_owned(),
            msg(SurveyDataMsg::Editor),
        ));
    }
    if pressable {
        if !items.is_empty() {
            items.push(Item::Separator);
        }
        items.push(Item::new(
            crate::t!("Properties").into_owned(),
            msg(SurveyDataMsg::Select(key)),
        ));
    }
    crate::ui::kit::menu::view(items)
}

/// The job's menu, on its own row.
fn job_menu() -> Element<'static, Message> {
    use crate::ui::kit::menu::Item;
    crate::ui::kit::menu::view(vec![
        Item::new(
            crate::t!("Select Members").into_owned(),
            msg(SurveyDataMsg::SelectPoints(None)),
        ),
        Item::new(
            crate::t!("Total Station Editor").into_owned(),
            msg(SurveyDataMsg::Editor),
        ),
        Item::new(
            crate::t!("Geoid grid...").into_owned(),
            Message::Command("SURVEYGEOID".into()),
        ),
        Item::Separator,
        Item::new(
            crate::t!("Expand all").into_owned(),
            msg(SurveyDataMsg::FoldAll(None, true)),
        ),
        Item::new(
            crate::t!("Collapse all").into_owned(),
            msg(SurveyDataMsg::FoldAll(None, false)),
        ),
        Item::Separator,
        Item::new(
            crate::t!("Properties").into_owned(),
            msg(SurveyDataMsg::Select(JOB_ROW.into())),
        ),
        Item::new(
            crate::t!("Close job").into_owned(),
            msg(SurveyDataMsg::CloseJob),
        ),
    ])
}

/// The file's properties, on the job's row.
fn job_details<'a>(state: &'a SurveyData) -> Element<'a, Message> {
    let name = state
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let mut lines: Vec<Element<'a, Message>> = vec![kit::form::section(name)];
    for (name, value) in &state.file_info {
        lines.push(kit::row_view(
            kit::name_text(name.clone()),
            kit::value_text(value.clone(), false),
            false,
            None,
        ));
    }
    kit::scroll_area(column(lines).spacing(2))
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
    if let Some(geoid) = &state.geoid_text {
        head = head.push(kit::value_text(geoid.clone(), true));
    }
    if let Some(note) = &state.note {
        head = head.push(kit::value_text(note.clone(), false));
    }
    let mut lines = Vec::new();
    // The job's own row, the file, over everything.
    let job_open = state.unfolded.contains(JOB_ROW);
    let file = state
        .path
        .as_ref()
        .and_then(|p| p.file_name())
        .map_or(tree.name.clone(), |n| n.to_string_lossy().into_owned());
    let job_row = kit::tree_row(file)
        .fold(job_open, msg(SurveyDataMsg::Toggle(JOB_ROW.into())))
        .on_press(msg(SurveyDataMsg::Select(JOB_ROW.into())))
        .selected(state.selected.as_deref() == Some(JOB_ROW))
        .view();
    lines.push(iced_aw::ContextMenu::new(job_row, job_menu).into());
    if job_open {
        rows(&tree.groups, state, 1, &mut lines);
    }
    let tree_view = container(kit::scroll_area(column(lines))).height(Length::FillPortion(3));
    let mut body = column![kit::band(head), tree_view];
    if let Some(n) = state.selected_node() {
        body = body.push(container(details(state, n)).height(Length::FillPortion(2)));
    } else if state.selected.as_deref() == Some(JOB_ROW) {
        body = body.push(container(job_details(state)).height(Length::FillPortion(2)));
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
        // The view adds the job's own row over them.
        s.unfolded.insert("s00000024".into());
        // The setup: its backsight and four shot rows.
        assert_eq!(count(&s), 8 + 4);
        s.selected = Some("r00000028".into());
        assert_eq!(s.selected_node().map(|n| n.name.as_str()), Some("T1"));
    }
}
