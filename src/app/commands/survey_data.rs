//! SURVEYDATA: the Survey Data panel, the raw data of a controller job as
//! a field book tree (#4613). `SURVEYDATA <file>` opens a JobXML file in
//! it; with no file it shows the job open, or asks for one.
//!
//! The controller file is only read. A target height edited in the panel,
//! or the instrument heights, target heights and prism constants of the
//! Total Station Editor, go to the job's edits file beside it
//! (`<file>.edits`) and move the COGO points reduced from the shots they
//! change, all as one undo step.
//!
//! `SURVEYGEOID [file|folder|AUTO]` sets the geoid grid the panel
//! recomputes heights with (see `ocs_survey::geoid`); by default the grid
//! named by the job is looked for where Trimble software keeps its grids.

use document::classes::civil as c3d;
use document::types::Vector3;
use iced::Task;
use ocs_survey::edits::{edits_path, Edits};
use ocs_survey::observations::{Grid, Measurement};
use ocs_survey::reduce::{with_tweak, Tweak};

use crate::app::{Message, OpenCADStudio};
use crate::command::CadCommand;
use crate::ui::dock::PanelId;
use crate::ui::window::survey_data::{SurveyDataMsg, JOB_ROW};
use crate::ui::window::ts_editor::{self, Cell};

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
        self.pick_survey_geoid(&observations);
        let mut info = file_info(&path, &job, &observations, &edits);
        if let Some(t) = &self.palettes.survey_data.geoid_text {
            info.push((crate::t!("Geoid grid").into_owned(), t.clone()));
        }
        let state = &mut self.palettes.survey_data;
        state.show_job(path, job, observations, edits);
        state.file_info = info;
        if self.dock_panel_visible(PanelId::TotalStationEditor) {
            let _ = self.dock_set_open(PanelId::TotalStationEditor, false);
        }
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
            SurveyDataMsg::FoldAll(key, open) => {
                let mut keys = Vec::new();
                if let Some(tree) = &state.tree {
                    match &key {
                        Some(k) => {
                            if let Some(n) = tree.find(k) {
                                folders(n, &mut keys);
                            }
                        }
                        None => {
                            keys.push(JOB_ROW.to_string());
                            tree.groups.iter().for_each(|g| folders(g, &mut keys));
                        }
                    }
                }
                for k in keys {
                    if open {
                        state.unfolded.insert(k);
                    } else if key.is_some() || k != JOB_ROW {
                        state.unfolded.remove(&k);
                    }
                }
            }
            SurveyDataMsg::SelectPoints(key) => self.select_survey_points(key.as_deref()),
            SurveyDataMsg::Editor => {
                return self.dock_set_open(PanelId::TotalStationEditor, true);
            }
            SurveyDataMsg::EditorInput(cell, text) => {
                state.editor.note = None;
                state.editor.typed.insert(cell, text);
            }
            SurveyDataMsg::EditorOk => return self.ts_editor_ok(),
            SurveyDataMsg::EditorCancel => {
                return self.dock_set_open(PanelId::TotalStationEditor, false);
            }
            SurveyDataMsg::CloseJob => {
                let open = state.open;
                *state = Default::default();
                state.open = open;
                return self.dock_set_open(PanelId::TotalStationEditor, false);
            }
        }
        Task::none()
    }

    /// Finds and reads the geoid grid for the job of `obs`, when its
    /// heights come from a geoid model: the SURVEYGEOID file, or the grid
    /// named by the job in the SURVEYGEOID folder (by default Trimble's).
    /// A grid read before is kept.
    fn pick_survey_geoid(&mut self, obs: &ocs_survey::observations::Observations) {
        let setting = self.prefs.survey_geoid.trim().to_string();
        let state = &mut self.palettes.survey_data;
        let cs = &obs.coordinate_system;
        let name = match cs.geoid.as_deref() {
            Some(n) if cs.vertical_adjustment.as_deref() == Some("GeoidModel") => n,
            _ => {
                state.geoid = None;
                state.geoid_file = None;
                state.geoid_text = None;
                return;
            }
        };
        let path = if setting.is_empty() {
            ocs_survey::geoid::trimble_folder().and_then(|d| ocs_survey::geoid::find_in(&d, name))
        } else {
            let p = std::path::PathBuf::from(&setting);
            if p.is_dir() {
                ocs_survey::geoid::find_in(&p, name)
            } else {
                Some(p)
            }
        };
        let Some(path) = path else {
            state.geoid = None;
            state.geoid_file = None;
            state.geoid_text = Some(
                crate::tf!(
                    "No geoid grid found for {}: GNSS heights are checked as ellipsoidal heights (SURVEYGEOID sets one).",
                    name
                )
                .into_owned(),
            );
            return;
        };
        if state.geoid_file.as_ref() != Some(&path) || state.geoid.is_none() {
            match ocs_survey::geoid::read_file(&path) {
                Ok(g) => {
                    state.geoid = Some(std::sync::Arc::new(g));
                    state.geoid_file = Some(path.clone());
                }
                Err(e) => {
                    state.geoid = None;
                    state.geoid_file = None;
                    state.geoid_text = Some(
                        crate::tf!("The geoid grid {} is not readable: {}", path.display(), e)
                            .into_owned(),
                    );
                    return;
                }
            }
        }
        let grid = state
            .geoid
            .as_ref()
            .map_or(String::new(), |g| g.name.clone());
        let file = path
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        state.geoid_text = Some(crate::tf!("Geoid grid: {} ({})", grid, file).into_owned());
    }

    /// SURVEYGEOID: sets the geoid grid file or folder (AUTO: Trimble's
    /// folder) and recomputes the job open in the panel with it.
    pub(in crate::app) fn set_survey_geoid(&mut self, setting: &str) {
        let setting = setting.trim().trim_matches('"');
        self.prefs.survey_geoid = if setting.eq_ignore_ascii_case("AUTO") {
            String::new()
        } else {
            setting.to_string()
        };
        self.save_config();
        let Some(path) = self.palettes.survey_data.path.clone() else {
            self.command_line.push_output(&crate::tf!(
                "SURVEYGEOID = {}",
                if self.prefs.survey_geoid.is_empty() {
                    "AUTO"
                } else {
                    &self.prefs.survey_geoid
                }
            ));
            return;
        };
        let (unfolded, selected) = (
            self.palettes.survey_data.unfolded.clone(),
            self.palettes.survey_data.selected.clone(),
        );
        if self.load_survey_data(&path.to_string_lossy()) {
            let state = &mut self.palettes.survey_data;
            state.unfolded = unfolded;
            state.selected = selected;
            let text = state.geoid_text.clone().unwrap_or_else(|| {
                crate::t!("The job's heights do not come from a geoid model.").into_owned()
            });
            self.command_line.push_output(&text);
        }
    }

    /// Opens the Total Station Editor over the foot of the drawing the first
    /// time, as wide as its table; after that wherever it was left.
    pub(in crate::app) fn open_ts_editor(&mut self) {
        let state = &mut self.palettes.survey_data;
        state.editor.open = true;
        state.editor.typed.clear();
        state.editor.note = None;
        let id = PanelId::TotalStationEditor;
        if !self.dock_ui.dock.is_placed(id) {
            let (ww, wh) = self.dock_workspace_size();
            let w = (ts_editor::CONTENT_WIDTH + 40.0).min(ww - 16.0);
            let h = 420.0_f32.min(wh * 0.6);
            self.dock_ui.dock.float(crate::ui::dock::FloatPanel::new(
                id,
                8.0,
                (wh - h - 8.0).max(0.0),
                w,
                h,
            ));
        }
        self.dock_ui.dock.raise_float(id);
        self.dock_reveal(id);
    }

    /// OK of the Total Station Editor: every value typed goes in the edits
    /// file (a value back at the one measured takes its edit out); a mean's
    /// target height and prism constant go to its faces too, unless typed
    /// for them. Then the points move, as one undo step.
    fn ts_editor_ok(&mut self) -> Task<Message> {
        let state = &mut self.palettes.survey_data;
        let (Some(obs), Some(tree)) = (&state.observations, &state.tree) else {
            return Task::none();
        };
        let typed = state.editor.typed.clone();
        let mut values: Vec<(Cell, f64)> = Vec::new();
        for (cell, text) in &typed {
            match ts_editor::parse(text, cell) {
                Some(v) => values.push((cell.clone(), v)),
                None => {
                    state.editor.note =
                        Some(crate::tf!("Not a number: {}", text.trim()).into_owned());
                    return Task::none();
                }
            }
        }
        // A mean's faces take its values.
        let mut faces: Vec<(Cell, f64)> = Vec::new();
        for (cell, v) in &values {
            let (Cell::TargetHeight(r) | Cell::PrismConstant(r)) = cell else {
                continue;
            };
            let Some(mean) = tree
                .find(&format!("r{r}m"))
                .or_else(|| tree.find(&format!("r{r}p")))
            else {
                continue;
            };
            for c in mean.children.iter().filter_map(|c| c.record_id.clone()) {
                let face = match cell {
                    Cell::TargetHeight(_) => Cell::TargetHeight(c),
                    _ => Cell::PrismConstant(c),
                };
                if !typed.contains_key(&face) {
                    faces.push((face, *v));
                }
            }
        }
        let mut edits = state.edits.clone();
        for (cell, v) in values.into_iter().chain(faces) {
            let same = ts_editor::measured(obs, &cell).is_some_and(|m| (m - v).abs() < 1e-9);
            let (map, key) = match &cell {
                Cell::InstrumentHeight(k) => (&mut edits.instrument_heights, k),
                Cell::TargetHeight(k) => (&mut edits.target_heights, k),
                Cell::PrismConstant(k) => (&mut edits.prism_constants, k),
            };
            if same {
                map.remove(key);
            } else {
                map.insert(key.clone(), v);
            }
        }
        if edits == state.edits {
            return self.dock_set_open(PanelId::TotalStationEditor, false);
        }
        match self.apply_survey_edits(edits) {
            Ok(moves) => {
                let head = crate::t!("Total Station Editor values saved.").into_owned();
                self.palettes.survey_data.note = Some(format!("{head} {moves}"));
                self.dock_set_open(PanelId::TotalStationEditor, false)
            }
            Err(e) => {
                self.palettes.survey_data.editor.note = Some(e);
                Task::none()
            }
        }
    }

    /// Selects in the drawing the point of row `key`, or with `None` every
    /// point of the job.
    fn select_survey_points(&mut self, key: Option<&str>) {
        let i = self.active_tab;
        let state = &self.palettes.survey_data;
        let (Some(job), Some(obs)) = (&state.job, &state.observations) else {
            return;
        };
        // Each point by name, with where it may stand: where the
        // controller put it and where an edit moved it.
        let mut wanted: Vec<(String, Vec<[f64; 2]>)> = Vec::new();
        match key {
            Some(k) => {
                let Some(n) = state.tree.as_ref().and_then(|t| t.find(k)) else {
                    return;
                };
                let mut at: Vec<[f64; 2]> = n.at.iter().map(|&(e, n)| [e, n]).collect();
                if let Some(g) = n
                    .record_id
                    .as_deref()
                    .and_then(|r| edited_grid(job, obs, &state.edits, r))
                {
                    at.push([g.east, g.north]);
                }
                wanted.push((n.name.clone(), at));
            }
            None => {
                for p in &job.points {
                    let mut at = vec![[p.east, p.north]];
                    if let Some(g) = p
                        .record_id
                        .as_deref()
                        .and_then(|r| edited_grid(job, obs, &state.edits, r))
                    {
                        at.push([g.east, g.north]);
                    }
                    wanted.push((p.name.clone(), at));
                }
            }
        }
        let doc = &self.tabs[i].scene.session.document;
        let points = c3d::cogo_points(doc);
        let mut handles = Vec::new();
        for (name, at) in &wanted {
            if let Some(p) = points.iter().find(|p| named(p, name) && near_any(p, at)) {
                if let Some(h) = super::point_tools::cogo_point_entity(doc, p.number) {
                    if !handles.contains(&h) {
                        handles.push(h);
                    }
                }
            }
        }
        let scene = &mut self.tabs[i].scene;
        scene.session.deselect_all();
        for h in &handles {
            scene.select_entity(*h, false);
        }
        let note = crate::tf!(
            "{} of {} points selected in the drawing.",
            handles.len(),
            wanted.len()
        )
        .into_owned();
        self.palettes.survey_data.note = Some(note);
    }

    /// Puts `edits` in the job's edits file (or takes the file away when
    /// there is none), shows them in the tree, and moves every drawing
    /// point reduced from a shot whose values they change, as one undo
    /// step. What moved, as a note; the reason when the file cannot be
    /// written (nothing then changes).
    fn apply_survey_edits(&mut self, edits: Edits) -> Result<String, String> {
        let i = self.active_tab;
        let state = &mut self.palettes.survey_data;
        let (Some(path), Some(job), Some(obs)) = (
            state.path.clone(),
            state.job.as_ref(),
            state.observations.as_ref(),
        ) else {
            return Err(crate::t!("No job open").into_owned());
        };
        // The points whose shot the change touches: from where they stand
        // now (with the old edits, or as the controller put them) to where
        // the new edits put them.
        let mut moves: Vec<(String, Vec<[f64; 2]>, Grid)> = Vec::new();
        for p in &job.points {
            let Some(record) = p.record_id.as_deref() else {
                continue;
            };
            let station = station_of_record(obs, record);
            let old = Tweak::of(&state.edits, record, station);
            let new = Tweak::of(&edits, record, station);
            if old == new {
                continue;
            }
            let Some(to) = with_tweak(job, obs, record, new) else {
                continue;
            };
            let mut from = vec![[p.east, p.north]];
            if let Some(g) = with_tweak(job, obs, record, old) {
                from.push([g.east, g.north]);
            }
            moves.push((p.name.clone(), from, to));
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
            return Err(crate::tf!("Unable to write the edits file: {}", e).into_owned());
        }
        state.edits = edits;
        state.rebuild();
        let info = file_info(
            &path,
            state.job.as_ref().unwrap_or(&Default::default()),
            state.observations.as_ref().unwrap_or(&Default::default()),
            &state.edits,
        );
        let mut info = info;
        if let Some(t) = &self.palettes.survey_data.geoid_text {
            info.push((crate::t!("Geoid grid").into_owned(), t.clone()));
        }
        self.palettes.survey_data.file_info = info;

        if moves.is_empty() {
            return Ok(
                crate::t!("The drawing has no point reduced from these shots.").into_owned(),
            );
        }
        let mut snapshot = false;
        let mut moved = Vec::new();
        let mut missing = Vec::new();
        for (name, from, to) in &moves {
            match self.move_survey_point(i, name, from, to, &mut snapshot) {
                Some(_) => moved.push((name, to.elevation)),
                None => missing.push(name.as_str()),
            }
        }
        let mut note = match moved.as_slice() {
            [] => String::new(),
            [(name, Some(z))] => {
                crate::tf!("Point {} elevation {}.", name, format!("{z:.3}")).into_owned()
            }
            _ => crate::tf!("{} points moved.", moved.len()).into_owned(),
        };
        if !missing.is_empty() {
            if !note.is_empty() {
                note.push(' ');
            }
            note.push_str(&crate::tf!("Not in the drawing: {}.", missing.join(", ")));
        }
        Ok(note)
    }

    /// Sets (or, with `None`, takes back) the target height of the selected
    /// shot and of the faces under it, and moves the point the shot was
    /// reduced to.
    fn edit_target_height(&mut self, height: Option<f64>) {
        let state = &mut self.palettes.survey_data;
        let Some(node) = state.selected_node() else {
            return;
        };
        let mut records: Vec<String> = node.record_id.iter().cloned().collect();
        records.extend(node.children.iter().filter_map(|c| c.record_id.clone()));
        let mut edits = state.edits.clone();
        for r in &records {
            match height {
                Some(h) => edits.target_heights.insert(r.clone(), h),
                None => edits.target_heights.remove(r),
            };
        }
        let head = match height {
            Some(h) => crate::tf!(
                "Target height {} saved in {}.",
                format!("{h:.3}"),
                state
                    .path
                    .as_deref()
                    .map(edits_path)
                    .unwrap_or_default()
                    .display()
            )
            .into_owned(),
            None => crate::t!("Target height back to the one measured.").into_owned(),
        };
        let note = match self.apply_survey_edits(edits) {
            Ok(moves) => format!("{head} {moves}"),
            Err(e) => e,
        };
        self.palettes.survey_data.note = Some(note);
    }

    /// Moves the COGO point named `name` (or numbered so) that stands at
    /// one of `from` to `to`; the first point moved takes the undo
    /// snapshot. `Some(true)` moved, `Some(false)`
    /// already there, `None` no such point in the drawing.
    fn move_survey_point(
        &mut self,
        i: usize,
        name: &str,
        from: &[[f64; 2]],
        to: &Grid,
        snapshot: &mut bool,
    ) -> Option<bool> {
        let doc = &self.tabs[i].scene.session.document;
        let point = c3d::cogo_points(doc)
            .into_iter()
            .find(|p| named(p, name) && near_any(p, from))?;
        let at = Vector3::new(to.east, to.north, to.elevation.unwrap_or(c3d::NO_ELEVATION));
        if (point.position.z - at.z).abs() < 1e-9
            && (point.position.x - at.x).abs() < 1e-9
            && (point.position.y - at.y).abs() < 1e-9
        {
            return Some(false);
        }
        let handle = super::point_tools::cogo_point_entity(doc, point.number)?;
        // One undo step for all the points one change moves.
        if !*snapshot {
            self.push_undo_snapshot(i, "SURVEYDATA");
            *snapshot = true;
        }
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

/// The drawing point is the one named `name` (or numbered so).
fn named(p: &c3d::CogoPoint, name: &str) -> bool {
    match &p.name {
        Some(n) => n.eq_ignore_ascii_case(name),
        None => p.number.to_string() == name,
    }
}

/// The drawing point stands within 2 mm of one of `at`.
fn near_any(p: &c3d::CogoPoint, at: &[[f64; 2]]) -> bool {
    at.iter()
        .any(|a| (p.position.x - a[0]).abs() < 0.002 && (p.position.y - a[1]).abs() < 0.002)
}

/// The setup record of total station record `record`.
fn station_of_record<'a>(
    obs: &'a ocs_survey::observations::Observations,
    record: &str,
) -> Option<&'a str> {
    obs.observations
        .iter()
        .find(|o| o.record_id == record)
        .and_then(|o| match &o.measurement {
            Measurement::TotalStation(s) => s.station_id.as_deref(),
            _ => None,
        })
}

/// Where the edits put the point of record `record`, when they change it.
fn edited_grid(
    job: &ocs_survey::SurveyJob,
    obs: &ocs_survey::observations::Observations,
    edits: &Edits,
    record: &str,
) -> Option<Grid> {
    let tweak = Tweak::of(edits, record, station_of_record(obs, record));
    (!tweak.is_none())
        .then(|| with_tweak(job, obs, record, tweak))
        .flatten()
}

/// The keys of `n` and of every row under it that folds.
fn folders(n: &ocs_survey::tree::Node, out: &mut Vec<String>) {
    if !n.children.is_empty() {
        out.push(n.key.clone());
        n.children.iter().for_each(|c| folders(c, out));
    }
}

/// The properties of controller file `path` and of its job.
fn file_info(
    path: &std::path::Path,
    job: &ocs_survey::SurveyJob,
    obs: &ocs_survey::observations::Observations,
    edits: &Edits,
) -> Vec<(String, String)> {
    let mut f = vec![(
        crate::t!("File name").into_owned(),
        path.file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
    )];
    if let Some(dir) = path.parent() {
        f.push((crate::t!("Folder").into_owned(), dir.display().to_string()));
    }
    f.push((crate::t!("File type").into_owned(), "Trimble JobXML".into()));
    if let Ok(m) = std::fs::metadata(path) {
        f.push((
            crate::t!("Size").into_owned(),
            format!("{} KB", m.len().div_ceil(1024)),
        ));
        if let Some(t) = m.modified().ok().and_then(utc_text) {
            f.push((crate::t!("Modified (UTC)").into_owned(), t));
        }
    }
    if let Some(name) = &job.name {
        f.push((crate::t!("Job").into_owned(), name.clone()));
    }
    let cs = &obs.coordinate_system;
    let system: Vec<&str> = [&cs.system, &cs.zone, &cs.geoid]
        .into_iter()
        .filter_map(|v| v.as_deref())
        .collect();
    if !system.is_empty() {
        f.push((
            crate::t!("Coordinate system").into_owned(),
            system.join(", "),
        ));
    }
    f.push((
        crate::t!("Points").into_owned(),
        job.points.len().to_string(),
    ));
    f.push((
        crate::t!("Station setups").into_owned(),
        obs.stations.len().to_string(),
    ));
    f.push((
        crate::t!("Observations").into_owned(),
        obs.observations.len().to_string(),
    ));
    let count =
        edits.target_heights.len() + edits.prism_constants.len() + edits.instrument_heights.len();
    f.push((
        crate::t!("Edits file").into_owned(),
        if count == 0 {
            crate::t!("none").into_owned()
        } else {
            crate::tf!("{} edits in {}", count, edits_path(path).display()).into_owned()
        },
    ));
    f
}

/// A file time as `yyyy-mm-dd hh:mm` in UTC.
fn utc_text(t: std::time::SystemTime) -> Option<String> {
    let secs = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days to a civil date (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60
    ))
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

fn start_surveygeoid(
    app: &mut OpenCADStudio,
    command_text: &str,
    i: usize,
) -> Option<Task<Message>> {
    let mut words = command_text.trim_start().splitn(2, char::is_whitespace);
    let _verb = words.next();
    match words.next().map(str::trim).filter(|w| !w.is_empty()) {
        Some(setting) => {
            app.set_survey_geoid(setting);
            Some(Task::none())
        }
        None if !crate::sys::file_dia() => {
            let command = crate::command::FreeTextValuePromptCommand::new(
                "SURVEYGEOID",
                "Enter geoid grid file or folder (AUTO for Trimble's folder):",
            );
            app.command_line.push_info(&command.prompt());
            app.tabs[i].active_cmd = Some(Box::new(command));
            Some(app.finish_dispatch(command_text))
        }
        None => {
            let filters = vec![(
                crate::t!("Geoid grids (*.ggf, *.gtx)").into_owned(),
                vec!["ggf".to_string(), "gtx".to_string()],
            )];
            let title = crate::t!("Geoid grid").into_owned();
            Some(Task::perform(
                super::dgn_import::pick(title, filters),
                |path| match path {
                    Some(path) => Message::Command(format!("SURVEYGEOID \"{path}\"")),
                    None => Message::Noop,
                },
            ))
        }
    }
}

inventory::submit!(crate::app::commands::AppCommandMatch {
    matches: |cmd| cmd
        .split_whitespace()
        .next()
        .is_some_and(|verb| verb.eq_ignore_ascii_case("SURVEYGEOID")),
    start: start_surveygeoid,
});

inventory::submit!(crate::command::CommandRegistration {
    names: &["SURVEYGEOID"]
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

    #[test]
    fn the_total_station_editor_moves_every_point_of_a_setup_as_one_undo_step() {
        let mut app = OpenCADStudio::new_for_test();
        app.automation_op(r#"{"op":"new"}"#);
        let dir = std::env::temp_dir().join(format!("ocs_tseditor_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("synthetic.jxl");
        let original = include_str!("../../../crates/ocs_survey/tests/data/synthetic_raw.jxl");
        std::fs::write(&file, original).unwrap();
        let edits_file = edits_path(&file);
        let _ = std::fs::remove_file(&edits_file);
        let i = app.active_tab;
        let _ = app.update(Message::Command(format!(
            "IMPORTJOBXML \"{}\"",
            file.display()
        )));
        let send = |app: &mut OpenCADStudio, m: SurveyDataMsg| {
            let _ = app.update(Message::SurveyData(m));
        };
        let z = |app: &OpenCADStudio, name: &str| elevation_of(app, i, name);
        let (t1, t2) = (z(&app, "T1"), z(&app, "T2"));

        // The job's menu: Select Members selects its points in the drawing.
        send(&mut app, SurveyDataMsg::SelectPoints(None));
        let selected = app.tabs[i].scene.session.selection_set.selected.len();
        assert!(selected >= 4, "{selected} selected");
        // Expand all opens every row that folds, Collapse all closes them
        // but the job's own row.
        send(&mut app, SurveyDataMsg::FoldAll(None, true));
        assert!(app.palettes.survey_data.unfolded.contains("s00000024"));
        send(&mut app, SurveyDataMsg::FoldAll(None, false));
        let unfolded = &app.palettes.survey_data.unfolded;
        assert!(unfolded.contains(JOB_ROW) && !unfolded.contains("s00000024"));

        // The editor: the setup's instrument 0.100 higher, T1's prism
        // constant typed as it is (no edit).
        send(&mut app, SurveyDataMsg::Editor);
        assert!(app.dock_panel_visible(PanelId::TotalStationEditor));
        send(
            &mut app,
            SurveyDataMsg::EditorInput(Cell::InstrumentHeight("00000024".into()), "1.65".into()),
        );
        send(
            &mut app,
            SurveyDataMsg::EditorInput(Cell::PrismConstant("00000028".into()), "x".into()),
        );
        send(&mut app, SurveyDataMsg::EditorOk);
        assert_eq!(
            app.palettes.survey_data.editor.note.as_deref(),
            Some("Not a number: x")
        );
        let pc = app
            .palettes
            .survey_data
            .observations
            .as_ref()
            .unwrap()
            .targets["00000025"]
            .prism_constant;
        send(
            &mut app,
            SurveyDataMsg::EditorInput(
                Cell::PrismConstant("00000028".into()),
                format!("{:.1}", pc * 1000.0),
            ),
        );
        send(&mut app, SurveyDataMsg::EditorOk);
        assert!(!app.dock_panel_visible(PanelId::TotalStationEditor));
        assert!((z(&app, "T1") - (t1 + 0.1)).abs() < 1e-6);
        assert!((z(&app, "T2") - (t2 + 0.1)).abs() < 1e-6);
        let text = std::fs::read_to_string(&edits_file).unwrap();
        assert!(
            text.ends_with("instrument-height 00000024 1.6500\n"),
            "{text}"
        );
        assert!(!text.contains("prism-constant"), "{text}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
        let tree = app.palettes.survey_data.tree.as_ref().unwrap();
        assert!(tree.find("s00000024").is_some_and(|n| n.edited));

        // One undo puts both points back.
        let _ = app.update(Message::History(crate::ui::messages::HistoryMsg::Undo));
        assert!((z(&app, "T1") - t1).abs() < 1e-9);
        assert!((z(&app, "T2") - t2).abs() < 1e-9);

        // Close job empties the panel; the drawing keeps its points.
        send(&mut app, SurveyDataMsg::CloseJob);
        assert!(app.palettes.survey_data.tree.is_none());
        assert!((z(&app, "T1") - t1).abs() < 1e-9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 2 by 2 Trimble grid file round the synthetic job, `n` everywhere.
    fn flat_ggf(name: &str, n: f32) -> Vec<u8> {
        let mut b = vec![0u8; 146];
        b[0] = 1;
        b[2..15].copy_from_slice(b"TNL GRID FILE");
        b[16..16 + name.len()].copy_from_slice(name.as_bytes());
        for (k, v) in [-28.0f64, -27.0, 152.5, 153.5, 1.0, 1.0].iter().enumerate() {
            b[0x30 + 8 * k..0x38 + 8 * k].copy_from_slice(&v.to_le_bytes());
        }
        b[0x60..0x64].copy_from_slice(&2i32.to_le_bytes());
        b[0x64..0x68].copy_from_slice(&2i32.to_le_bytes());
        b[0x8e] = 2;
        for _ in 0..4 {
            b.extend(n.to_le_bytes());
        }
        b
    }

    #[test]
    fn surveygeoid_sets_the_grid_the_job_is_recomputed_with() {
        let mut app = OpenCADStudio::new_for_test();
        app.automation_op(r#"{"op":"new"}"#);
        let dir = std::env::temp_dir().join(format!("ocs_surveygeoid_{}", std::process::id()));
        let grids = dir.join("grids");
        std::fs::create_dir_all(&grids).unwrap();
        let file = dir.join("synthetic.jxl");
        std::fs::write(
            &file,
            include_str!("../../../crates/ocs_survey/tests/data/synthetic_raw.jxl"),
        )
        .unwrap();
        std::fs::write(grids.join("other.ggf"), flat_ggf("EGM96", 0.0)).unwrap();
        std::fs::write(grids.join("aus.ggf"), flat_ggf("AUSGeoid2020", 42.0)).unwrap();
        let _ = app.update(Message::Command(format!(
            "SURVEYDATA \"{}\"",
            file.display()
        )));

        // A folder: the grid the job names is found in it by its header.
        let _ = app.update(Message::Command(format!(
            "SURVEYGEOID \"{}\"",
            grids.display()
        )));
        let state = &app.palettes.survey_data;
        assert_eq!(
            state.geoid_text.as_deref(),
            Some("Geoid grid: AUSGeoid2020 (aus.ggf)")
        );
        let tree = state.tree.as_ref().unwrap();
        assert_eq!(tree.geoid_grid.as_deref(), Some("AUSGeoid2020"));
        // G1 checked on its elevation: within 0.1 mm.
        assert!(tree.worst().unwrap() < 1e-4);
        assert!(state.file_info.iter().any(|(k, _)| k == "Geoid grid"));

        // A file is used as it is; one that is not a grid says so.
        let bad = dir.join("bad.ggf");
        std::fs::write(&bad, b"not a grid").unwrap();
        let _ = app.update(Message::Command(format!(
            "SURVEYGEOID \"{}\"",
            bad.display()
        )));
        let text = app.palettes.survey_data.geoid_text.clone().unwrap();
        assert!(
            text.starts_with("The geoid grid ") && text.ends_with("not a Trimble grid file"),
            "{text}"
        );
        assert!(app
            .palettes
            .survey_data
            .tree
            .as_ref()
            .unwrap()
            .geoid_grid
            .is_none());

        // AUTO goes back to Trimble's folder.
        let _ = app.update(Message::Command("SURVEYGEOID AUTO".into()));
        assert!(app.prefs.survey_geoid.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
