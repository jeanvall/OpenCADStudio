//! The raw data of a job as a tree, the way a surveyor reads a field book:
//! each total station setup with its backsight and then its side shots,
//! each GNSS base with the vectors measured from it, then the points that
//! were keyed in or copied. Every row carries what it measured, how far its
//! recomputation lands from the controller's coordinates, and where it is.
//!
//! The tree is plain data: a panel only draws it.

use std::collections::HashMap;

use crate::edits::Edits;
use crate::geoid::GeoidGrid;
use crate::model::{PointSource, SurveyJob};
use crate::observations::{Measurement, Observation, Observations, TotalStationShot};
use crate::reduce::{check_with, geoid_in_use, with_tweak, Residual, Tweak};

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// The heading of the total station setups.
    Setups,
    /// The heading of the GNSS bases and their vectors.
    GnssBases,
    /// The heading of the keyed-in, copied and other points.
    OtherPoints,
    /// A total station setup.
    Setup,
    /// A backsight orientation of a setup.
    Backsight,
    /// A total station shot to the backsight.
    BacksightShot,
    /// Any other total station shot.
    Shot,
    /// A two-face measurement: the controller's mean, or the mean of a face
    /// 1 and face 2 shot, with the face shots under it.
    MeanShot,
    /// A GNSS base.
    Base,
    /// A GNSS vector.
    Vector,
    /// A point that is not an observation (keyed in, copied ...).
    Point,
}

impl NodeKind {
    /// A heading of the tree rather than a record.
    pub fn is_heading(self) -> bool {
        matches!(self, Self::Setups | Self::GnssBases | Self::OtherPoints)
    }
}

/// One row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// A key unique in the tree, for the panel's fold state.
    pub key: String,
    pub kind: NodeKind,
    /// The point, station or base name (empty for a heading).
    pub name: String,
    /// The feature code, when the record has one.
    pub code: String,
    /// The raw values, ready to show.
    pub detail: String,
    /// The larger of the horizontal and vertical residual (metres) against
    /// the controller, when this record was recomputed.
    pub residual: Option<f64>,
    /// Deleted on the controller: shown, but kept apart.
    pub deleted: bool,
    /// Easting and northing of the point, to zoom to.
    pub at: Option<(f64, f64)>,
    /// The field book record, for an observation.
    pub record_id: Option<String>,
    /// The target height of a total station shot.
    pub target_height: Option<f64>,
    /// Every raw value of the record, as name and value, for a full view.
    pub fields: Vec<(String, String)>,
    /// The target height was edited (in the job's edits file).
    pub edited: bool,
    /// The raw shot, for a total station row (a face pair: their mean).
    pub shot: Option<TotalStationShot>,
    pub children: Vec<Node>,
}

impl Node {
    fn new(key: String, kind: NodeKind, name: &str) -> Self {
        Self {
            key,
            kind,
            name: name.to_string(),
            code: String::new(),
            detail: String::new(),
            residual: None,
            deleted: false,
            at: None,
            record_id: None,
            target_height: None,
            fields: Vec::new(),
            edited: false,
            shot: None,
            children: Vec::new(),
        }
    }

    /// The largest residual in this row and all rows under it, deleted
    /// records left out.
    pub fn worst(&self) -> Option<f64> {
        let own = self.residual.filter(|_| !self.deleted);
        self.children
            .iter()
            .filter_map(Node::worst)
            .chain(own)
            .reduce(f64::max)
    }

    /// A shot to the backsight, or a mean of such shots.
    pub fn is_backsight(&self) -> bool {
        match self.kind {
            NodeKind::BacksightShot => true,
            NodeKind::MeanShot => {
                !self.children.is_empty()
                    && self
                        .children
                        .iter()
                        .all(|c| c.kind == NodeKind::BacksightShot)
            }
            _ => false,
        }
    }

    /// The backsight orientation record a shot was turned from.
    pub fn orientation(&self) -> Option<&str> {
        self.shot
            .as_ref()
            .and_then(|s| s.orientation_id.as_deref())
            .or_else(|| self.children.first().and_then(Node::orientation))
    }

    /// The number of records (rows that are not headings) under this one.
    pub fn count(&self) -> usize {
        self.children
            .iter()
            .map(|c| usize::from(!c.kind.is_heading()) + c.count())
            .sum()
    }
}

/// A whole job as a tree.
#[derive(Debug, Clone, PartialEq)]
pub struct JobTree {
    pub name: String,
    /// The coordinate system in a few words (`GDA2020 Zone 56, AUSGeoid2020`).
    pub coordinate_system: String,
    /// How many records were recomputed and checked.
    pub checked: usize,
    /// Records that could not be recomputed, with the reason.
    pub not_checked: Vec<(String, &'static str)>,
    /// The headings (setups, GNSS, other points) that have rows under them.
    pub groups: Vec<Node>,
    /// The geoid grid the heights were recomputed with, by name.
    pub geoid_grid: Option<String>,
}

impl JobTree {
    /// The row with key `key`.
    pub fn find(&self, key: &str) -> Option<&Node> {
        fn walk<'a>(nodes: &'a [Node], key: &str) -> Option<&'a Node> {
            nodes.iter().find_map(|n| {
                if n.key == key {
                    Some(n)
                } else {
                    walk(&n.children, key)
                }
            })
        }
        walk(&self.groups, key)
    }

    /// The largest residual of the job, deleted records left out.
    pub fn worst(&self) -> Option<f64> {
        self.groups.iter().filter_map(Node::worst).reduce(f64::max)
    }
}

/// An angle in degrees as `DDD°MM'SS.S"`.
pub fn dms(degrees: f64) -> String {
    let tenths = (degrees.rem_euclid(360.0) * 36_000.0).round() as u64 % (360 * 36_000);
    let (d, rest) = (tenths / 36_000, tenths % 36_000);
    let (m, s) = (rest / 600, rest % 600);
    format!("{d}°{m:02}'{:02}.{}\"", s / 10, s % 10)
}

/// `StandardResection` as `Standard resection`.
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

fn record_order(id: &str) -> u64 {
    u64::from_str_radix(id, 16).unwrap_or(u64::MAX)
}

/// Builds the tree of a job from its reduced points and raw observations.
pub fn build(job: &SurveyJob, obs: &Observations) -> JobTree {
    build_with(job, obs, &Edits::default())
}

/// [`build`], showing the job's `edits`.
pub fn build_with(job: &SurveyJob, obs: &Observations, edits: &Edits) -> JobTree {
    build_full(job, obs, edits, None)
}

/// [`build_with`], recomputed with geoid grid `geoid` (see
/// [`crate::reduce::check_with`]).
pub fn build_full(
    job: &SurveyJob,
    obs: &Observations,
    edits: &Edits,
    geoid: Option<&GeoidGrid>,
) -> JobTree {
    let checked = check_with(job, obs, geoid);
    let residuals: HashMap<&str, &Residual> = checked
        .residuals
        .iter()
        .map(|r| (r.record_id.as_str(), r))
        .collect();
    let grid_of_record: HashMap<&str, (f64, f64)> = job
        .points
        .iter()
        .filter_map(|p| Some((p.record_id.as_deref()?, (p.east, p.north))))
        .collect();
    let leaf = |o: &Observation, kind: NodeKind| {
        let mut n = Node::new(format!("r{}", o.record_id), kind, &o.point);
        n.code = o.code.clone();
        n.record_id = Some(o.record_id.clone());
        n.detail = shot_detail(obs, o);
        n.fields = shot_fields(obs, o);
        if let Measurement::TotalStation(s) = &o.measurement {
            n.shot = Some(s.clone());
            n.target_height = s
                .target_id
                .as_deref()
                .and_then(|t| obs.targets.get(t))
                .map(|t| t.height);
            let target = s.target_id.as_deref().and_then(|t| obs.targets.get(t));
            let tweak = Tweak::of(edits, &o.record_id, s.station_id.as_deref());
            if let Some(height) = tweak.target_height {
                n.fields.push((
                    "Target height (field)".into(),
                    n.target_height.map_or("-".into(), |h| format!("{h:.4}")),
                ));
                n.fields
                    .push(("Target height (edited)".into(), format!("{height:.4}")));
                n.detail = n.detail.replace(
                    &format!("HT {:.3}", target.map_or(0.0, |t| t.height)),
                    &format!("HT {height:.3} (edited)"),
                );
                n.target_height = Some(height);
            } else if let Some(h) = n.target_height {
                n.fields.push(("Target height".into(), format!("{h:.4}")));
            }
            if let Some(c) = tweak.prism_constant {
                n.fields.push((
                    "Prism constant (edited)".into(),
                    format!("{:+.1} mm", c * 1000.0),
                ));
                n.detail = n.detail.replace(
                    &format!(
                        "PC {:+.1} mm",
                        target.map_or(0.0, |t| t.prism_constant) * 1000.0
                    ),
                    &format!("PC {:+.1} mm (edited)", c * 1000.0),
                );
            }
            if let Some(h) = tweak.instrument_height {
                n.fields
                    .push(("Instrument height (edited)".into(), format!("{h:.4}")));
            }
            if !tweak.is_none() {
                n.edited = true;
                if let Some(g) = with_tweak(job, obs, &o.record_id, tweak) {
                    n.fields.push((
                        "E, N with the edit".into(),
                        format!("{:.4}, {:.4}", g.east, g.north),
                    ));
                    if let Some(z) = g.elevation {
                        n.fields
                            .push(("Elevation with the edit".into(), format!("{z:.4}")));
                    }
                }
            }
            if s.mean_of.is_some() {
                n.kind = NodeKind::MeanShot;
            }
        }
        n.deleted = o.deleted;
        n.residual = residuals
            .get(o.record_id.as_str())
            .map(|r| r.horizontal().max(r.d_up.map_or(0.0, f64::abs)));
        n.at = o
            .computed
            .map(|g| (g.east, g.north))
            .or_else(|| grid_of_record.get(o.record_id.as_str()).copied());
        n
    };

    let mut groups = Vec::new();

    // Total station setups, in field book order.
    let mut setup_ids: Vec<&String> = obs.stations.keys().collect();
    setup_ids.sort_by_key(|id| record_order(id));
    let mut setups = Node::new("setups".into(), NodeKind::Setups, "");
    for id in setup_ids {
        let station = &obs.stations[id];
        let mut setup = Node::new(format!("s{id}"), NodeKind::Setup, &station.name);
        let shots: Vec<&Observation> = obs
            .observations
            .iter()
            .filter(|o| matches!(&o.measurement, Measurement::TotalStation(s) if s.station_id.as_ref() == Some(id)))
            .collect();
        let mut parts = vec![match edits.instrument_heights.get(id.as_str()) {
            Some(h) => {
                setup.edited = true;
                format!("HI {h:.3} (edited)")
            }
            None => format!("HI {:.3}", station.instrument_height),
        }];
        if (station.scale_factor - 1.0).abs() > 1e-12 {
            parts.push(format!("scale {:.8}", station.scale_factor));
        }
        if let Some(kind) = &station.kind {
            parts.push(words(kind));
        }
        if let Some(model) = station
            .instrument_id
            .as_deref()
            .and_then(|i| obs.instruments.get(i))
            .and_then(|i| i.model.clone())
        {
            parts.push(model);
        }
        setup.detail = parts.join(" · ");
        setup.at = job
            .points
            .iter()
            .rev()
            .find(|p| p.name == station.name)
            .map(|p| (p.east, p.north));

        let is_backsight = |o: &Observation| o.classification.as_deref() == Some("BackSight");
        // Its shots in the order they were measured, the faces of a
        // two-face measurement gathered under their mean.
        let mut items = face_groups(&shots, |o| {
            let kind = if is_backsight(o) {
                NodeKind::BacksightShot
            } else {
                NodeKind::Shot
            };
            leaf(o, kind)
        });
        // Its backsights first, each with the shots to it, then the rest.
        let mut orientation_ids: Vec<&String> = obs
            .orientations
            .iter()
            .filter(|(_, o)| o.station_record.as_ref() == Some(id))
            .map(|(k, _)| k)
            .collect();
        orientation_ids.sort_by_key(|k| record_order(k));
        for oid in &orientation_ids {
            let orientation = &obs.orientations[*oid];
            let target = orientation.backsight.as_deref().unwrap_or("");
            let mut node = Node::new(format!("o{oid}"), NodeKind::Backsight, target);
            let mut parts = Vec::new();
            if let Some(f1) = orientation.face1_reading {
                parts.push(format!("F1 {}", dms(f1)));
            }
            if let Some(f2) = orientation.face2_reading {
                parts.push(format!("F2 {}", dms(f2)));
            }
            parts.push(format!("correction {}", dms(orientation.correction)));
            node.detail = parts.join(" · ");
            node.fields = vec![
                ("Station".into(), orientation.station.clone()),
                ("Backsight".into(), target.to_string()),
                ("Orientation correction".into(), dms(orientation.correction)),
            ];
            if let Some(r) = orientation.mean_reading() {
                node.fields.push(("Mean backsight reading".into(), dms(r)));
            }
            node.at = job
                .points
                .iter()
                .find(|p| p.name == target)
                .map(|p| (p.east, p.north));
            let (mine, rest): (Vec<Node>, Vec<Node>) = items
                .into_iter()
                .partition(|n| n.is_backsight() && n.orientation() == Some(oid.as_str()));
            node.children = mine;
            items = rest;
            setup.children.push(node);
        }
        setup.children.extend(items);
        setups.children.push(setup);
    }
    if !setups.children.is_empty() {
        groups.push(setups);
    }

    // GNSS bases, in the order they were first used.
    let mut bases = Node::new("bases".into(), NodeKind::GnssBases, "");
    for o in &obs.observations {
        let Measurement::Gnss(v) = &o.measurement else {
            continue;
        };
        let at = bases
            .children
            .iter()
            .position(|b| b.name == v.base)
            .unwrap_or_else(|| {
                let mut b = Node::new(format!("b{}", v.base), NodeKind::Base, &v.base);
                b.detail = format!("antenna {:.3}", v.base_antenna_height);
                b.at = job
                    .points
                    .iter()
                    .find(|p| p.name == v.base)
                    .map(|p| (p.east, p.north));
                bases.children.push(b);
                bases.children.len() - 1
            });
        let mut parts = vec![format!("antenna {:.3}", v.antenna_height)];
        if let Some(p) = job
            .points
            .iter()
            .find(|p| p.record_id.as_deref() == Some(o.record_id.as_str()))
            .and_then(|p| p.precision)
        {
            if let (Some(h), Some(vv)) = (p.horizontal, p.vertical) {
                parts.push(format!("precision H {h:.3} V {vv:.3}"));
            }
        }
        if let Some(n) = v.quality.satellites {
            parts.push(format!("{n} satellites"));
        }
        if let Some(pdop) = v.quality.pdop {
            parts.push(format!("PDOP {pdop:.1}"));
        }
        if let Some(t) = v.tilt {
            let tilt = (t.pitch.to_radians().cos() * t.roll.to_radians().cos())
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees();
            parts.push(format!("tilt {tilt:.1}°"));
        }
        if let Some(m) = &o.method {
            parts.push(words(m));
        }
        let mut node = leaf(o, NodeKind::Vector);
        node.detail = parts.join(" · ");
        bases.children[at].children.push(node);
    }
    if !bases.children.is_empty() {
        groups.push(bases);
    }

    // Points that are not observations.
    let measured: std::collections::HashSet<&str> = obs
        .observations
        .iter()
        .map(|o| o.record_id.as_str())
        .collect();
    let mut others = Node::new("others".into(), NodeKind::OtherPoints, "");
    for p in &job.points {
        if matches!(p.source, PointSource::Gnss | PointSource::TotalStation)
            && p.record_id.as_deref().is_some_and(|r| measured.contains(r))
        {
            continue;
        }
        let key = format!("p{}", p.record_id.as_deref().unwrap_or(&p.name));
        let mut n = Node::new(key, NodeKind::Point, &p.name);
        n.code = p.code.clone();
        let mut parts = vec![p.source.label().to_string()];
        if let Some(m) = &p.method {
            parts.push(words(m));
        }
        if let Some(c) = &p.classification {
            parts.push(words(c));
        }
        n.detail = parts.join(" · ");
        n.at = Some((p.east, p.north));
        others.children.push(n);
    }
    if !others.children.is_empty() {
        groups.push(others);
    }

    let cs = &obs.coordinate_system;
    let coordinate_system = [
        cs.datum.clone(),
        cs.zone.clone(),
        cs.scale_only.map(|s| format!("plain grid, scale {s}")),
        cs.horizontal_adjustment
            .clone()
            .filter(|a| a != "NoAdjustment")
            .map(|a| format!("site calibration ({})", words(&a).to_lowercase())),
        cs.geoid.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");

    JobTree {
        name: job.name.clone().unwrap_or_default(),
        coordinate_system,
        checked: checked.residuals.len(),
        not_checked: checked.not_checked,
        groups,
        geoid_grid: geoid_in_use(cs, geoid).map(|g| g.name.clone()),
    }
}

/// A shot's raw values: circle readings, distance, target and face.
fn shot_detail(obs: &Observations, o: &Observation) -> String {
    let Measurement::TotalStation(s) = &o.measurement else {
        return String::new();
    };
    let mut parts = vec![
        if s.mean_of.is_some() {
            format!("turned {}", dms(s.horizontal_circle))
        } else {
            format!("HA {}", dms(s.horizontal_circle))
        },
        format!("VA {}", dms(s.vertical_circle)),
    ];
    if let Some(sd) = s.slope_distance {
        parts.push(format!("SD {sd:.3}"));
    }
    if let Some(t) = s.target_id.as_deref().and_then(|t| obs.targets.get(t)) {
        parts.push(format!("HT {:.3}", t.height));
        if t.prism_constant != 0.0 {
            parts.push(format!("PC {:+.1} mm", t.prism_constant * 1000.0));
        }
    }
    match s.mean_of {
        Some([h, _, _]) => parts.push(format!(
            "mean of {h} round{}",
            if h == 1 { "" } else { "s" }
        )),
        None => {
            parts.push(
                if s.vertical_circle > 180.0 {
                    "F2"
                } else {
                    "F1"
                }
                .to_string(),
            );
            if let Some(m) = o.method.as_deref().filter(|m| *m != "DirectReading") {
                parts.push(words(m));
            }
        }
    }
    parts.join(" · ")
}

/// A shot's raw values, every one, as name and value.
fn shot_fields(obs: &Observations, o: &Observation) -> Vec<(String, String)> {
    let mut f: Vec<(String, String)> = vec![("Point".into(), o.point.clone())];
    if !o.code.is_empty() {
        f.push(("Code".into(), o.code.clone()));
    }
    if let Some(m) = &o.method {
        f.push(("Method".into(), words(m)));
    }
    if let Some(c) = &o.classification {
        f.push(("Classification".into(), words(c)));
    }
    match &o.measurement {
        Measurement::TotalStation(s) => {
            if let Some([h, v, d]) = s.mean_of {
                f.push(("Turned angle (mean)".into(), dms(s.horizontal_circle)));
                f.push(("Zenith angle (mean)".into(), dms(s.vertical_circle)));
                f.push(("Mean of".into(), format!("{h} HA, {v} VA, {d} SD")));
            } else {
                f.push((
                    "Face".into(),
                    if s.vertical_circle > 180.0 { "2" } else { "1" }.into(),
                ));
                f.push(("Horizontal circle".into(), dms(s.horizontal_circle)));
                f.push(("Zenith angle".into(), dms(s.vertical_circle)));
            }
            if let Some(sd) = s.slope_distance {
                f.push(("Slope distance".into(), format!("{sd:.4}")));
            }
            if let Some(t) = s.target_id.as_deref().and_then(|t| obs.targets.get(t)) {
                f.push((
                    "Prism constant".into(),
                    format!("{:+.1} mm", t.prism_constant * 1000.0),
                ));
                if let Some(p) = &t.prism_type {
                    f.push(("Prism".into(), p.clone()));
                }
            }
            if let Some(e) = s.horizontal_error {
                f.push(("HA standard error".into(), format!("{:.1}\"", e * 3600.0)));
            }
            if let Some(e) = s.vertical_error {
                f.push(("VA standard error".into(), format!("{:.1}\"", e * 3600.0)));
            }
            if let Some(e) = s.distance_error {
                f.push(("SD standard error".into(), format!("{:.4}", e)));
            }
        }
        Measurement::Gnss(v) => {
            f.push(("Base".into(), v.base.clone()));
            f.push((
                "Base antenna height".into(),
                format!("{:.3}", v.base_antenna_height),
            ));
            f.push((
                "dX dY dZ".into(),
                format!("{:.4} {:.4} {:.4}", v.delta[0], v.delta[1], v.delta[2]),
            ));
            f.push((
                "Antenna height (to phase centre)".into(),
                format!("{:.4}", v.antenna_height),
            ));
            if let Some(m) = v.measured_antenna_height {
                f.push(("Antenna height (measured)".into(), format!("{m:.4}")));
            }
            if let Some(t) = v.tilt {
                f.push((
                    "Pitch, roll, yaw".into(),
                    format!("{:.2}°, {:.2}°, {:.2}°", t.pitch, t.roll, t.yaw),
                ));
            }
            let q = &v.quality;
            if let Some(n) = q.satellites {
                f.push(("Satellites".into(), n.to_string()));
            }
            if let (Some(p), Some(h), Some(vd)) = (q.pdop, q.hdop, q.vdop) {
                f.push((
                    "PDOP, HDOP, VDOP".into(),
                    format!("{p:.1}, {h:.1}, {vd:.1}"),
                ));
            }
            if let (Some(h), Some(vv)) = (q.horizontal_sd, q.vertical_sd) {
                f.push(("Standard deviation H, V".into(), format!("{h:.4}, {vv:.4}")));
            }
            if let Some(e) = v.error_scale {
                f.push(("Error scale".into(), format!("{e:.3}")));
            }
        }
    }
    if let Some(g) = o.computed {
        f.push((
            "Controller E, N".into(),
            format!("{:.4}, {:.4}", g.east, g.north),
        ));
        if let Some(z) = g.elevation {
            f.push(("Controller elevation".into(), format!("{z:.4}")));
        }
    }
    if o.deleted {
        f.push(("Deleted".into(), "yes".into()));
    }
    f
}

/// The shots of a setup, the faces of each two-face measurement gathered
/// under their mean: under the controller's own mean record when there is
/// one, else under a mean of a face 1 and a face 2 shot taken one after the
/// other to the same point.
fn face_groups(shots: &[&Observation], leaf: impl Fn(&Observation) -> Node) -> Vec<Node> {
    let mut items: Vec<Node> = Vec::new();
    for o in shots {
        let node = leaf(o);
        if node.kind != NodeKind::MeanShot {
            items.push(node);
            continue;
        }
        // The controller's mean: its faces are the shots to the same point
        // since the last mean of it.
        let mut mean = node;
        let mut first = None;
        let mut i = items.len();
        while i > 0 {
            i -= 1;
            let n = &items[i];
            if n.name != mean.name {
                continue;
            }
            if n.kind == NodeKind::MeanShot {
                break;
            }
            first = Some(i);
        }
        let at = first.unwrap_or(items.len());
        let mut faces = Vec::new();
        let mut j = at;
        while j < items.len() {
            if items[j].name == mean.name && items[j].kind != NodeKind::MeanShot {
                faces.push(items.remove(j));
            } else {
                j += 1;
            }
        }
        mean.key = format!("{}m", mean.key);
        mean.children = faces;
        items.insert(at, mean);
    }
    // Face 1 and face 2 shots to one point, one after the other, with no
    // mean of their own.
    let mut out: Vec<Node> = Vec::new();
    for n in items {
        let pairs = out.last().is_some_and(|p| {
            p.kind != NodeKind::MeanShot
                && p.name == n.name
                && p.kind == n.kind
                && face_of(p) != face_of(&n)
                && face_of(p).is_some()
                && face_of(&n).is_some()
        });
        if pairs {
            let first = out.pop().expect("a previous shot");
            out.push(face_pair(first, n));
        } else {
            out.push(n);
        }
    }
    out
}

fn face_of(n: &Node) -> Option<bool> {
    n.shot
        .as_ref()
        .filter(|s| s.mean_of.is_none())
        .map(|s| s.vertical_circle > 180.0)
}

/// A face 1 and face 2 shot under their mean (computed here, in face 1
/// terms: circle readings, zenith angle and slope distance).
fn face_pair(a: Node, b: Node) -> Node {
    let mut mean = Node::new(format!("{}p", a.key), NodeKind::MeanShot, &a.name);
    mean.code = a.code.clone();
    mean.at = a.at;
    mean.deleted = a.deleted && b.deleted;
    mean.target_height = a.target_height;
    let (f1, f2) = if face_of(&a) == Some(false) {
        (&a, &b)
    } else {
        (&b, &a)
    };
    if let (Some(s1), Some(s2)) = (&f1.shot, &f2.shot) {
        let wrap = |x: f64| (x + 180.0).rem_euclid(360.0) - 180.0;
        let hc = (s1.horizontal_circle
            + wrap(s2.horizontal_circle - 180.0 - s1.horizontal_circle) / 2.0)
            .rem_euclid(360.0);
        let vc = (s1.vertical_circle + (360.0 - s2.vertical_circle)) / 2.0;
        let sd = s1
            .slope_distance
            .zip(s2.slope_distance)
            .map(|(x, y)| (x + y) / 2.0);
        let spread = |x: f64| format!("{:.1}\"", x * 3600.0);
        mean.detail = [
            Some(format!("HA {}", dms(hc))),
            Some(format!("VA {}", dms(vc))),
            sd.map(|d| format!("SD {d:.3}")),
            mean.target_height.map(|h| format!("HT {h:.3}")),
            Some("faces 1 and 2".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        mean.fields = vec![
            ("Point".into(), a.name.clone()),
            ("Faces".into(), "1 and 2".into()),
            ("Horizontal circle (mean)".into(), dms(hc)),
            ("Zenith angle (mean)".into(), dms(vc)),
            (
                "Face 1 − face 2 horizontal".into(),
                spread(wrap(s1.horizontal_circle - (s2.horizontal_circle - 180.0))),
            ),
            (
                "Face 1 + face 2 zenith − 360°".into(),
                spread(s1.vertical_circle + s2.vertical_circle - 360.0),
            ),
        ];
        if let (Some(sd), Some(d1), Some(d2)) = (sd, s1.slope_distance, s2.slope_distance) {
            mean.fields
                .push(("Slope distance (mean)".into(), format!("{sd:.4}")));
            mean.fields
                .push(("Face 1 − face 2 distance".into(), format!("{:.4}", d1 - d2)));
        }
        let mut shot = s1.clone();
        shot.horizontal_circle = hc;
        shot.vertical_circle = vc;
        shot.slope_distance = sd;
        mean.shot = Some(shot);
    }
    mean.children = vec![a, b];
    mean
}
