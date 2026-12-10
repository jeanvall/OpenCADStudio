//! The raw data tree of the synthetic job (`data/synthetic_raw.jxl`).

use ocs_survey::jobxml::{read, read_observations};
use ocs_survey::tree::{build, dms, JobTree, Node, NodeKind};

const TEXT: &str = include_str!("data/synthetic_raw.jxl");

fn tree() -> JobTree {
    build(&read(TEXT).unwrap(), &read_observations(TEXT).unwrap())
}

fn kinds(nodes: &[Node]) -> Vec<(NodeKind, &str)> {
    nodes.iter().map(|n| (n.kind, n.name.as_str())).collect()
}

#[test]
fn angles_read_in_degrees_minutes_and_seconds() {
    assert_eq!(dms(12.3456), "12°20'44.2\"");
    assert_eq!(dms(192.3466), "192°20'47.8\"");
    assert_eq!(dms(359.999_999), "0°00'00.0\"");
    assert_eq!(dms(-0.5), "359°30'00.0\"");
}

#[test]
fn setups_then_bases_then_other_points() {
    let t = tree();
    assert_eq!(t.name, "SYNTHETIC RAW");
    assert_eq!(t.coordinate_system, "GDA2020, Zone 56, AUSGeoid2020");
    assert_eq!(
        kinds(&t.groups),
        [
            (NodeKind::Setups, ""),
            (NodeKind::GnssBases, ""),
            (NodeKind::OtherPoints, "")
        ]
    );
    assert_eq!(t.checked, 8);
    assert!(t.worst().is_some_and(|w| w < 2e-4));

    let bases = &t.groups[1].children;
    assert_eq!(kinds(bases), [(NodeKind::Base, "BASE1")]);
    let vector = &bases[0].children[0];
    assert_eq!(
        (vector.kind, vector.name.as_str()),
        (NodeKind::Vector, "G1")
    );
    assert!(vector.detail.contains("tilt 11.2°"), "{}", vector.detail);
    assert!(vector.detail.contains("precision H 0.008 V 0.012"));

    let others = &t.groups[2].children;
    assert_eq!(
        kinds(others),
        [
            (NodeKind::Point, "BASE1"),
            (NodeKind::Point, "STN1"),
            (NodeKind::Point, "BS1")
        ]
    );
}

#[test]
fn a_setup_lists_its_backsight_first_then_its_shots_in_order() {
    let t = tree();
    let setup = &t.groups[0].children[0];
    assert_eq!((setup.kind, setup.name.as_str()), (NodeKind::Setup, "STN1"));
    assert!(setup.detail.starts_with("HI 1.550 · Station setup"));
    assert_eq!(setup.at, Some((501_200.0, 6_969_500.0)));
    assert_eq!(
        kinds(&setup.children),
        [
            (NodeKind::Backsight, "BS1"),
            (NodeKind::Shot, "T1"),
            (NodeKind::Shot, "T2"),
            (NodeKind::MeanShot, "T3"),
        ]
    );
    let backsight = &setup.children[0];
    assert!(backsight.detail.contains("F1 12°20'44.2\""));
    assert!(backsight.detail.contains("F2 192°20'47.8\""));

    let t1 = &setup.children[1];
    assert_eq!(t1.code, "TK01");
    assert_eq!(t1.target_height, Some(1.6));
    assert_eq!(t1.record_id.as_deref(), Some("00000028"));
    assert!(t1.detail.starts_with(
        "HA 45°00'00.0\" · VA 88°00'00.0\" · SD 120.500 · HT 1.600 · PC -35.0 mm · F1"
    ));
    assert!(t1.residual.is_some_and(|r| r < 2e-4));
    let field = |n: &Node, k: &str| {
        n.fields
            .iter()
            .find(|(f, _)| f == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(field(t1, "Slope distance").as_deref(), Some("120.5000"));
    assert_eq!(field(t1, "Face").as_deref(), Some("1"));
}

#[test]
fn the_faces_of_a_two_face_measurement_sit_under_their_mean() {
    let t = tree();
    let setup = &t.groups[0].children[0];
    // The controller's mean of the backsight gathers both faces, though
    // the side shots were measured between them.
    let means = &setup.children[0].children;
    assert_eq!(kinds(means), [(NodeKind::MeanShot, "BS1")]);
    let mean = &means[0];
    assert_eq!(mean.record_id.as_deref(), Some("0000002B"));
    assert!(
        mean.detail
            .starts_with("turned 0°00'00.0\" · VA 89°30'00.0\""),
        "{}",
        mean.detail
    );
    assert!(mean.detail.ends_with("mean of 1 round"));
    assert!(mean.residual.is_some_and(|r| r < 2e-4));
    let faces: Vec<_> = mean
        .children
        .iter()
        .map(|c| (c.kind, c.record_id.as_deref().unwrap()))
        .collect();
    assert_eq!(
        faces,
        [
            (NodeKind::BacksightShot, "00000027"),
            (NodeKind::BacksightShot, "0000002A")
        ]
    );

    // A face 1 and face 2 pair with no mean record: the mean is worked out.
    let pair = &setup.children[3];
    assert_eq!(pair.children.len(), 2);
    assert_eq!(pair.record_id, None);
    assert!(
        pair.detail
            .starts_with("HA 300°00'00.9\" · VA 91°00'00.0\" · SD 60.001"),
        "{}",
        pair.detail
    );
    let field = |k: &str| {
        pair.fields
            .iter()
            .find(|(f, _)| f == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        field("Horizontal circle (mean)").as_deref(),
        Some("300°00'00.9\"")
    );
    assert_eq!(
        field("Face 1 − face 2 horizontal").as_deref(),
        Some("-1.8\"")
    );
    assert_eq!(
        field("Face 1 − face 2 distance").as_deref(),
        Some("-0.0010")
    );
    assert!(pair.worst().is_some_and(|w| w < 2e-4));
}

#[test]
fn an_edited_target_height_shows_with_its_new_elevation() {
    use ocs_survey::edits::Edits;
    use ocs_survey::tree::build_with;
    let mut edits = Edits::default();
    edits.target_heights.insert("00000028".into(), 1.8);
    let t = build_with(
        &read(TEXT).unwrap(),
        &read_observations(TEXT).unwrap(),
        &edits,
    );
    let t1 = t.find("r00000028").unwrap();
    assert!(t1.edited);
    assert_eq!(t1.target_height, Some(1.8));
    assert!(t1.detail.contains("HT 1.800 (edited)"), "{}", t1.detail);
    let field = |k: &str| {
        t1.fields
            .iter()
            .find(|(f, _)| f == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(field("Target height (field)").as_deref(), Some("1.6000"));
    assert_eq!(field("Elevation with the edit").as_deref(), Some("13.9552"));
    // The others are as measured.
    let t2 = t.find("r00000029").unwrap();
    assert!(!t2.edited);
    assert_eq!(t.find("nothing"), None);
}
