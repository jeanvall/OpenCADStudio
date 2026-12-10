//! SURVEYDATA: the Survey Data panel, the raw data of a controller job as
//! a field book tree (#4613). `SURVEYDATA <file>` opens a JobXML file in
//! it; with no file it shows the job open, or asks for one.
//!
//! The controller file is only read. A target height edited in the panel
//! goes to the job's edits file beside it (`<file>.edits`) and, when the
//! shot is the one the point was reduced from, moves that COGO point in
//! the drawing as one undo step.

use document::classes::civil as c3d;
use document::types::Vector3;
use iced::Task;
use ocs_survey::edits::{edits_path, Edits};

use crate::app::{Message, OpenCADStudio};
use crate::command::CadCommand;
use crate::ui::dock::PanelId;
use crate::ui::window::survey_data::SurveyDataMsg;

/// Half the width of the window a zoom to a point shows (metres).
const ZOOM_HALF: f64 = 15.0;

fn start_surveydata(
    app: &mut OpenCADStudio,
    command_text: &str,
    i: usize,
) -> Option<Task<Message>> {
    let mut words = command_text.trim_start().splitn(2, char::is_whitespace);
    let _verb = words.next();
    match words.next().map(|p| p.trim().trim_matches('"').to_string()) {
        Some(path) if path.is_empty() => Some(Task::none()),
        Some(path) => Some(app.open_survey_data(&path)),
        None if app.palettes.survey_data.tree.is_some() => {
            Some(app.dock_set_open(PanelId::SurveyData, true))
        }
        None if !crate::sys::file_dia() => {
            let command = crate::command::FreeTextValuePromptCommand::new(
                "SURVEYDATA",
                "Enter JobXML file name:",
            );
            app.command_line.push_info(&command.prompt());
            app.tabs[i].active_cmd = Some(Box::new(command));
            Some(app.finish_dispatch(command_text))
        }
        None => {
            let filters = vec![(
                crate::t!("JobXML files (*.jxl)").into_owned(),
                vec!["jxl".to_string(), "xml".to_string()],
            )];
            let title = crate::t!("Survey Data").into_owned();
            Some(Task::perform(
                super::dgn_import::pick(title, filters),
                |path| match path {
                    Some(path) => Message::Command(format!("SURVEYDATA \"{path}\"")),
                    None => Message::Noop,
                },
            ))
        }
    }
}

impl OpenCADStudio {
    /// Reads the JobXML file at `path` (and its edits file, if any) into
    /// the Survey Data panel and opens the panel.
    pub(crate) fn open_survey_data(&mut self, path: &str) -> Task<Message> {
        if self.load_survey_data(path) {
            self.dock_set_open(PanelId::SurveyData, true)
        } else {
            Task::none()
        }
    }

    /// Reads the JobXML file at `path` into the panel without opening it.
    /// False, with the reason on the command line, when it cannot be read.
    pub(crate) fn load_survey_data(&mut self, path: &str) -> bool {
        let Some(bytes) = crate::scene::model::pdf_raster::source_bytes(path) else {
            self.command_line
                .push_error(&crate::tf!("Unable to read the JobXML file: {}", path));
            return false;
        };
        let text = String::from_utf8_lossy(&bytes);
        let read = ocs_survey::jobxml::read(&text)
            .and_then(|job| Ok((job, ocs_survey::jobxml::read_observations(&text)?)));
        let (job, observations) = match read {
            Ok(r) => r,
            Err(e) => {
                self.command_line
                    .push_error(&crate::tf!("Unable to read the JobXML file: {}", e));
                return false;
            }
        };
        let path = std::path::PathBuf::from(path);
        let edits = match std::fs::read_to_string(edits_path(&path)) {
            Ok(text) => match Edits::parse(&text) {
                Ok(e) => e,
                Err(e) => {
                    self.command_line.push_error(&crate::tf!(
                        "The edits file is not readable, left out: {}",
                        e
                    ));
                    Edits::default()
                }
            },
            Err(_) => Edits::default(),
        };
        self.palettes
            .survey_data
            .show_job(path, job, observations, edits);
        true
    }

    pub(in crate::app) fn on_survey_data(&mut self, message: SurveyDataMsg) -> Task<Message> {
        let state = &mut self.palettes.survey_data;
        match message {
            SurveyDataMsg::Toggle(key) => {
                if !state.unfolded.remove(&key) {
                    state.unfolded.insert(key);
                }
            }
            SurveyDataMsg::Select(key) => {
                state.selected = Some(key);
                state.note = None;
                state.height_text = state
                    .selected_node()
                    .and_then(|n| n.target_height)
                    .map_or(String::new(), |h| format!("{h:.3}"));
            }
            SurveyDataMsg::Zoom(key) => {
                let at = state
                    .tree
                    .as_ref()
                    .and_then(|t| t.find(&key))
                    .and_then(|n| n.at);
                state.selected = Some(key);
                if let Some((e, n)) = at {
                    let d = glam::DVec3::new(ZOOM_HALF, ZOOM_HALF, 0.0);
                    let c = glam::DVec3::new(e, n, 0.0);
                    self.handle_zoom_to_window(c - d, c + d);
                }
            }
            SurveyDataMsg::HeightInput(text) => state.height_text = text,
            SurveyDataMsg::HeightApply => {
                let text = state.height_text.trim().to_string();
                match text
                    .parse::<f64>()
                    .ok()
                    .filter(|h| h.is_finite() && h.abs() < 1000.0)
                {
                    Some(h) => self.edit_target_height(Some(h)),
                    None => {
                        self.palettes.survey_data.note =
                            Some(crate::tf!("Not a target height: {}", text).into_owned());
                    }
                }
            }
            SurveyDataMsg::HeightRevert => self.edit_target_height(None),
        }
        Task::none()
    }

    /// Sets (or, with `None`, takes back) the target height of the selected
    /// shot and of the faces under it, writes the edits file, and moves the
    /// point the shot was reduced to.
    fn edit_target_height(&mut self, height: Option<f64>) {
        let i = self.active_tab;
        let state = &mut self.palettes.survey_data;
        let Some(node) = state.selected_node() else {
            return;
        };
        let mut records: Vec<String> = node.record_id.iter().cloned().collect();
        records.extend(node.children.iter().filter_map(|c| c.record_id.clone()));
        let (Some(path), Some(job), Some(obs)) = (
            state.path.clone(),
            state.job.as_ref(),
            state.observations.as_ref(),
        ) else {
            return;
        };
        // The drawing point to move: the job's point reduced from one of
        // these records, found in the drawing by name and position.
        let reduced = job
            .points
            .iter()
            .find(|p| p.record_id.as_ref().is_some_and(|r| records.contains(r)));
        let target = reduced.and_then(|p| {
            let record = p.record_id.as_deref()?;
            let moved = match height {
                Some(h) => ocs_survey::reduce::with_target_height(job, obs, record, h)?,
                None => ocs_survey::observations::Grid {
                    east: p.east,
                    north: p.north,
                    elevation: p.elevation,
                },
            };
            Some((
                p.name.clone(),
                [p.east, p.north, p.elevation.unwrap_or(c3d::NO_ELEVATION)],
                moved,
            ))
        });

        let mut edits = state.edits.clone();
        for r in &records {
            match height {
                Some(h) => edits.target_heights.insert(r.clone(), h),
                None => edits.target_heights.remove(r),
            };
        }
        let file_name = path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let edits_file = edits_path(&path);
        let written = if edits.is_empty() {
            match std::fs::remove_file(&edits_file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            std::fs::write(&edits_file, edits.to_text(&file_name))
        };
        if let Err(e) = written {
            state.note = Some(crate::tf!("Unable to write the edits file: {}", e).into_owned());
            return;
        }
        state.edits = edits;
        state.rebuild();

        let mut note = match height {
            Some(h) => crate::tf!(
                "Target height {} saved in {}.",
                format!("{h:.3}"),
                edits_file.display()
            )
            .into_owned(),
            None => crate::t!("Target height back to the one measured.").into_owned(),
        };
        if let Some((name, was, moved)) = target {
            match self.move_survey_point(i, &name, was, &moved) {
                Some(true) => note.push(' '),
                Some(false) => {}
                None => {
                    note.push(' ');
                    note.push_str(&crate::tf!("Point {} is not in the drawing.", name));
                }
            }
            if let Some(z) = moved.elevation {
                note.push_str(&crate::tf!(
                    "Point {} elevation {}.",
                    name,
                    format!("{z:.3}")
                ));
            }
        } else {
            note.push(' ');
            note.push_str(&crate::t!(
                "The drawing has no point reduced from this shot."
            ));
        }
        self.palettes.survey_data.note = Some(note);
    }

    /// Moves the COGO point named `name` (or numbered so) that stands at
    /// `was` to `to`, as one undo step. `Some(true)` moved, `Some(false)`
    /// already there, `None` no such point in the drawing.
    fn move_survey_point(
        &mut self,
        i: usize,
        name: &str,
        was: [f64; 3],
        to: &ocs_survey::observations::Grid,
    ) -> Option<bool> {
        let doc = &self.tabs[i].scene.session.document;
        let near = |p: &c3d::CogoPoint| {
            (p.position.x - was[0]).abs() < 0.002 && (p.position.y - was[1]).abs() < 0.002
        };
        let point = c3d::cogo_points(doc).into_iter().find(|p| {
            let named = match &p.name {
                Some(n) => n.eq_ignore_ascii_case(name),
                None => p.number.to_string() == name,
            };
            named && near(p)
        })?;
        let at = Vector3::new(to.east, to.north, to.elevation.unwrap_or(c3d::NO_ELEVATION));
        if (point.position.z - at.z).abs() < 1e-9
            && (point.position.x - at.x).abs() < 1e-9
            && (point.position.y - at.y).abs() < 1e-9
        {
            return Some(false);
        }
        let handle = super::point_tools::cogo_point_entity(doc, point.number)?;
        self.push_undo_snapshot(i, "SURVEYDATA");
        let scene = &mut self.tabs[i].scene;
        match c3d::set_cogo_point(
            &mut scene.session.document,
            handle,
            point.number,
            at,
            point.description.as_deref(),
        ) {
            Ok(()) => {
                scene.bump_entities(&[(handle, crate::scene::ChangeKind::Modified)]);
                self.tabs[i].dirty = true;
                Some(true)
            }
            Err(e) => {
                self.command_line.push_error(&e.to_string());
                Some(false)
            }
        }
    }
}

inventory::submit!(crate::app::commands::AppCommandMatch {
    matches: |cmd| cmd
        .split_whitespace()
        .next()
        .is_some_and(|verb| verb.eq_ignore_ascii_case("SURVEYDATA")),
    start: start_surveydata,
});

inventory::submit!(crate::command::CommandRegistration {
    names: &["SURVEYDATA"]
});

#[cfg(test)]
mod tests {
    use super::*;

    fn elevation_of(app: &OpenCADStudio, i: usize, name: &str) -> f64 {
        c3d::cogo_points(&app.tabs[i].scene.session.document)
            .into_iter()
            .find(|p| p.name.as_deref() == Some(name) || p.number.to_string() == name)
            .map(|p| p.position.z)
            .expect("the point is in the drawing")
    }

    #[test]
    fn a_target_height_edit_moves_the_point_and_goes_to_the_edits_file() {
        let mut app = OpenCADStudio::new_for_test();
        app.automation_op(r#"{"op":"new"}"#);
        let dir = std::env::temp_dir().join(format!("ocs_surveydata_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("synthetic raw.jxl");
        std::fs::write(
            &file,
            include_str!("../../../crates/ocs_survey/tests/data/synthetic_raw.jxl"),
        )
        .unwrap();
        let edits_file = edits_path(&file);
        let _ = std::fs::remove_file(&edits_file);
        let i = app.active_tab;

        // IMPORTJOBXML puts the points in the drawing and the job in the panel.
        let _ = app.update(Message::Command(format!(
            "IMPORTJOBXML \"{}\"",
            file.display()
        )));
        assert_eq!(app.command_line.last_error, None);
        assert!(app.palettes.survey_data.tree.is_some());
        let _ = app.update(Message::Command("SURVEYDATA".into()));
        assert!(app.dock_panel_visible(PanelId::SurveyData));
        assert!(
            app.dock_ui.dock.is_placed(PanelId::SurveyData),
            "the panel has a place on screen"
        );
        assert!((elevation_of(&app, i, "T1") - 14.155165684604496).abs() < 1e-9);

        // T1 with a 1.800 target instead of 1.600: 0.200 lower.
        let _ = app.update(Message::SurveyData(SurveyDataMsg::Select(
            "r00000028".into(),
        )));
        assert_eq!(app.palettes.survey_data.height_text, "1.600");
        let _ = app.update(Message::SurveyData(SurveyDataMsg::HeightInput(
            "1.8".into(),
        )));
        let _ = app.update(Message::SurveyData(SurveyDataMsg::HeightApply));
        assert!((elevation_of(&app, i, "T1") - (14.155165684604496 - 0.2)).abs() < 1e-6);
        let text = std::fs::read_to_string(&edits_file).unwrap();
        assert!(text.ends_with("target-height 00000028 1.8000\n"), "{text}");
        assert!(app
            .palettes
            .survey_data
            .selected_node()
            .is_some_and(|n| n.edited));
        // The controller file is as it was.
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            include_str!("../../../crates/ocs_survey/tests/data/synthetic_raw.jxl")
        );

        // One undo puts the point back.
        let _ = app.update(Message::History(crate::ui::messages::HistoryMsg::Undo));
        assert!((elevation_of(&app, i, "T1") - 14.155165684604496).abs() < 1e-9);
        // Opening the job again shows the edit from the edits file.
        let _ = app.update(Message::Command(format!(
            "SURVEYDATA \"{}\"",
            file.display()
        )));
        let tree = app.palettes.survey_data.tree.as_ref().unwrap();
        assert!(tree
            .find("r00000028")
            .is_some_and(|n| n.edited && n.target_height == Some(1.8)));

        // Back to the measured height: the edits file goes, the point stays
        // where the controller put it.
        let _ = app.update(Message::SurveyData(SurveyDataMsg::Select(
            "r00000028".into(),
        )));
        let _ = app.update(Message::SurveyData(SurveyDataMsg::HeightRevert));
        assert!(!edits_file.exists());
        assert!((elevation_of(&app, i, "T1") - 14.155165684604496).abs() < 1e-9);
        assert!(app
            .palettes
            .survey_data
            .selected_node()
            .is_some_and(|n| !n.edited));

        // A shot whose point was reduced from another record leaves the
        // drawing alone (BS1 is a keyed-in point).
        let _ = app.update(Message::SurveyData(SurveyDataMsg::Select(
            "r00000027".into(),
        )));
        let _ = app.update(Message::SurveyData(SurveyDataMsg::HeightInput("x".into())));
        let _ = app.update(Message::SurveyData(SurveyDataMsg::HeightApply));
        assert_eq!(
            app.palettes.survey_data.note.as_deref(),
            Some("Not a target height: x")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
