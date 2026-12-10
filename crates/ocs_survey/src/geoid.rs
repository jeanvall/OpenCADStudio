//! Geoid grids (#4613): the geoid separation N (ellipsoidal height minus
//! elevation) at a latitude and longitude, interpolated bilinearly between
//! the four grid nodes round it.
//!
//! Two file formats are read:
//!
//! - **Trimble grid files** (`.ggf`), the ones Trimble Access and Trimble
//!   Business Center install (`C:\ProgramData\Trimble\GeoData` on
//!   Windows). Little-endian: a 146-byte header (`TNL GRID FILE`, the
//!   geoid's name, the south, north, west and east edges and the row and
//!   column spacing in degrees as `f64`, the rows and columns as `i32`,
//!   the value that marks a node with no value as `f64` at 0x78, the row
//!   order at 0x8e: 1 from the south edge, 2 from the north), then one
//!   `f32` separation a node, row by row, west to east.
//! - **GTX** (NOAA's open grid format, also used by PROJ). Big-endian: the
//!   south-west node's latitude and longitude, the row and column spacing
//!   (`f64`), the rows and columns (`i32`), then one `f32` a node, row by
//!   row from the south edge, west to east; -88.8888 marks no value.
//!
//! No grid comes with OCS: they are large, and each has its own licence.

use std::path::{Path, PathBuf};

/// A geoid grid in memory.
#[derive(Debug, Clone, PartialEq)]
pub struct GeoidGrid {
    /// The geoid's name, as the file gives it (the file name for GTX).
    pub name: String,
    /// The south and west edges (degrees).
    pub south: f64,
    pub west: f64,
    /// Node spacing (degrees).
    pub d_lat: f64,
    pub d_lon: f64,
    pub rows: usize,
    pub cols: usize,
    /// Separations (metres), row by row from the south edge, west to east.
    /// NaN where the grid has no value.
    values: Vec<f32>,
}

/// GTX's mark of a node with no value.
const GTX_NO_VALUE: f32 = -88.8888;
/// The size of a Trimble grid file's header.
const GGF_HEADER: usize = 146;
const GGF_MAGIC: &[u8] = b"TNL GRID FILE";

impl GeoidGrid {
    /// A grid from its south-west node (latitude, longitude), its node
    /// spacing (latitude, longitude), its size (rows, columns) and its
    /// values, row by row from the south edge.
    pub fn new(
        name: &str,
        (south, west): (f64, f64),
        (d_lat, d_lon): (f64, f64),
        (rows, cols): (usize, usize),
        values: Vec<f32>,
    ) -> Result<Self, String> {
        if rows < 2 || cols < 2 || values.len() != rows * cols {
            return Err(format!(
                "a {rows} by {cols} grid needs {} values, not {}",
                rows * cols,
                values.len()
            ));
        }
        if !(d_lat > 0.0 && d_lon > 0.0 && south.is_finite() && west.is_finite()) {
            return Err("the grid's spacing or edges are not usable".into());
        }
        Ok(Self {
            name: name.to_string(),
            south,
            west,
            d_lat,
            d_lon,
            rows,
            cols,
            values,
        })
    }

    /// The separation at `latitude`, `longitude` (degrees), or None outside
    /// the grid or next to a node with no value.
    pub fn separation(&self, latitude: f64, longitude: f64) -> Option<f64> {
        let y = (latitude - self.south) / self.d_lat;
        let mut x = (longitude - self.west) / self.d_lon;
        // A grid round the world takes a longitude a turn off.
        let turn = 360.0 / self.d_lon;
        if x < 0.0 && x + turn <= (self.cols - 1) as f64 {
            x += turn;
        }
        let (rmax, cmax) = ((self.rows - 1) as f64, (self.cols - 1) as f64);
        // A point on the north or east edge reads the last cell.
        if !(0.0..=rmax).contains(&y) || !(0.0..=cmax).contains(&x) {
            return None;
        }
        let (r, c) = (
            (y.floor() as usize).min(self.rows - 2),
            (x.floor() as usize).min(self.cols - 2),
        );
        let (fy, fx) = (y - r as f64, x - c as f64);
        let at = |r: usize, c: usize| f64::from(self.values[r * self.cols + c]);
        let (a, b, d, e) = (at(r, c), at(r, c + 1), at(r + 1, c), at(r + 1, c + 1));
        let n = (a * (1.0 - fx) + b * fx) * (1.0 - fy) + (d * (1.0 - fx) + e * fx) * fy;
        n.is_finite().then_some(n)
    }
}

fn f64_le(b: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(b[at..at + 8].try_into().expect("8 bytes"))
}

fn i32_le(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(b[at..at + 4].try_into().expect("4 bytes"))
}

/// The geoid name in a Trimble grid file's header (`header` may be just
/// the first bytes of the file), or None when it is not one.
pub fn ggf_name(header: &[u8]) -> Option<String> {
    if header.len() < 48 || &header[2..2 + GGF_MAGIC.len()] != GGF_MAGIC {
        return None;
    }
    let name = &header[16..48];
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(String::from_utf8_lossy(&name[..end]).trim().to_string())
}

/// Reads a Trimble grid file (`.ggf`).
pub fn read_ggf(bytes: &[u8]) -> Result<GeoidGrid, String> {
    let name = ggf_name(bytes).ok_or("not a Trimble grid file")?;
    if bytes.len() < GGF_HEADER {
        return Err("the grid file is cut short".into());
    }
    let (south, north, west) = (
        f64_le(bytes, 0x30),
        f64_le(bytes, 0x38),
        f64_le(bytes, 0x40),
    );
    let (d_lat, d_lon) = (f64_le(bytes, 0x50), f64_le(bytes, 0x58));
    let (rows, cols) = (i32_le(bytes, 0x60), i32_le(bytes, 0x64));
    let (rows, cols) = (
        usize::try_from(rows).map_err(|_| "a negative row count")?,
        usize::try_from(cols).map_err(|_| "a negative column count")?,
    );
    let count = rows.checked_mul(cols).ok_or("too many nodes")?;
    let data = &bytes[GGF_HEADER..];
    if data.len() < count * 4 {
        return Err(format!(
            "the grid file is cut short: {count} values, {} bytes",
            data.len()
        ));
    }
    if ((north - south) / d_lat - (rows as f64 - 1.0)).abs() > 1e-6 {
        return Err("the grid's rows do not fit its edges".into());
    }
    let from_north = match bytes[0x8e] {
        1 => false,
        2 => true,
        o => return Err(format!("the grid's row order is not known ({o})")),
    };
    // The mark of a node with no value (none when 0).
    let no_value = f64_le(bytes, 0x78) as f32;
    let mut values = Vec::with_capacity(count);
    for i in 0..rows {
        let r = if from_north { rows - 1 - i } else { i };
        let row = &data[r * cols * 4..(r + 1) * cols * 4];
        values.extend(row.as_chunks::<4>().0.iter().map(|v| {
            let v = f32::from_le_bytes(*v);
            if no_value != 0.0 && v == no_value {
                f32::NAN
            } else {
                v
            }
        }));
    }
    GeoidGrid::new(&name, (south, west), (d_lat, d_lon), (rows, cols), values)
}

/// Reads a GTX grid, named `name`.
pub fn read_gtx(bytes: &[u8], name: &str) -> Result<GeoidGrid, String> {
    if bytes.len() < 40 {
        return Err("not a GTX grid".into());
    }
    let f = |at: usize| f64::from_be_bytes(bytes[at..at + 8].try_into().expect("8 bytes"));
    let i = |at: usize| i32::from_be_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
    let (south, mut west, d_lat, d_lon) = (f(0), f(8), f(16), f(24));
    let (rows, cols) = (
        usize::try_from(i(32)).map_err(|_| "a negative row count")?,
        usize::try_from(i(36)).map_err(|_| "a negative column count")?,
    );
    let count = rows.checked_mul(cols).ok_or("too many nodes")?;
    if bytes.len() < 40 + count * 4 {
        return Err(format!("the GTX grid is cut short: {count} values"));
    }
    if west >= 180.0 {
        west -= 360.0;
    }
    let values = bytes[40..40 + count * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| f32::from_be_bytes(*v))
        .map(|v| {
            if (v - GTX_NO_VALUE).abs() < 1e-3 {
                f32::NAN
            } else {
                v
            }
        })
        .collect();
    GeoidGrid::new(name, (south, west), (d_lat, d_lon), (rows, cols), values)
}

/// Reads the grid file at `path`, by its extension (`.ggf` or `.gtx`).
pub fn read_file(path: &Path) -> Result<GeoidGrid, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    match ext.as_deref() {
        Some("ggf") => read_ggf(&bytes),
        Some("gtx") => {
            let name = path
                .file_stem()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned());
            read_gtx(&bytes, &name)
        }
        _ => Err("a geoid grid is a .ggf or .gtx file".into()),
    }
}

/// A geoid name for comparing: letters and digits, lower case, without
/// "australia" and the like (the controller writes the same model as
/// "AUSGeoid2020(Australia)" or "AUSGEOID 2020 2017-0908").
fn key(name: &str) -> String {
    let k: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    k.replace("australia", "")
}

/// How well grid name `grid` names job geoid `job`: 0 not at all; else
/// the longer the name the two share, the higher, and the same name
/// highest. One name may go on past the other only where the two kinds of
/// character meet the same way: "AUSGeoid2020" names "AUSGEOID 2020
/// 2017-0908" (a date after the model's year), but "AUSGeoid" (98) does
/// not name it, nor "AUSGeoid2020" "AUSGeoid2020 v2".
pub fn name_match(job: &str, grid: &str) -> usize {
    let (j, g) = (key(job), key(grid));
    if j.is_empty() || g.is_empty() {
        return 0;
    }
    if j == g {
        return 2 * j.len() + 1;
    }
    let (long, short) = if j.len() > g.len() {
        (&j, &g)
    } else {
        (&g, &j)
    };
    if !long.starts_with(short.as_str()) {
        return 0;
    }
    let before = short.as_bytes()[short.len() - 1];
    let after = long.as_bytes()[short.len()];
    if before.is_ascii_digit() == after.is_ascii_digit() {
        2 * short.len()
    } else {
        0
    }
}

/// The grid in `folder` for job geoid `name`: a `.ggf` whose header names
/// it (the best match), else a `.ggf` or `.gtx` whose file name does.
pub fn find_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let mut best: Option<(usize, PathBuf)> = None;
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase());
        let stem = path
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let score = match ext.as_deref() {
            Some("ggf") => {
                let mut head = [0u8; 48];
                let named = std::fs::File::open(&path)
                    .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head))
                    .ok()
                    .and_then(|()| ggf_name(&head));
                named
                    .map_or(0, |n| name_match(name, &n))
                    .max(name_match(name, &stem))
            }
            Some("gtx") => name_match(name, &stem),
            _ => 0,
        };
        let better = match &best {
            None => score > 0,
            // The closer name, then the shorter file name (the plain model
            // before its variants), so the pick does not hang on the
            // order the folder lists its files.
            Some((s, p)) => {
                score > *s
                    || score == *s && score > 0 && path.as_os_str().len() < p.as_os_str().len()
            }
        };
        if better {
            best = Some((score, path));
        }
    }
    best.map(|(_, p)| p)
}

/// Where Trimble software keeps its geoid grids on this computer, when it
/// is there.
pub fn trimble_folder() -> Option<PathBuf> {
    let base = std::env::var_os("ProgramData")?;
    let dir = Path::new(&base).join("Trimble").join("GeoData");
    dir.is_dir().then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 by 4 grid, 1° apart from 30° S 150° E, N = row + column / 10.
    fn small() -> GeoidGrid {
        let values = (0..3)
            .flat_map(|r| (0..4).map(move |c| r as f32 + c as f32 / 10.0))
            .collect();
        GeoidGrid::new("TEST", (-30.0, 150.0), (1.0, 1.0), (3, 4), values).unwrap()
    }

    #[test]
    fn separations_interpolate_between_the_four_nodes_round_a_point() {
        let g = small();
        assert_eq!(g.separation(-30.0, 150.0), Some(0.0));
        // A plane fits bilinear interpolation exactly.
        let n = g.separation(-29.25, 151.5).unwrap();
        assert!((n - (0.75 + 0.15)).abs() < 1e-6, "{n}");
        // The north-east corner and the edges are inside.
        assert!((g.separation(-28.0, 153.0).unwrap() - 2.3).abs() < 1e-6);
        assert_eq!(g.separation(-27.9, 151.0), None);
        assert_eq!(g.separation(-29.0, 149.9), None);
    }

    #[test]
    fn a_node_with_no_value_gives_none_round_it() {
        let mut g = small();
        g.values[5] = f32::NAN;
        assert_eq!(g.separation(-29.0, 151.0), None);
        assert!(g.separation(-28.0, 153.0).is_some());
    }

    /// `g` as a Trimble grid file.
    fn ggf(g: &GeoidGrid) -> Vec<u8> {
        let mut b = vec![0u8; GGF_HEADER];
        b[0] = 1;
        b[2..2 + GGF_MAGIC.len()].copy_from_slice(GGF_MAGIC);
        b[16..16 + g.name.len()].copy_from_slice(g.name.as_bytes());
        let north = g.south + g.d_lat * (g.rows - 1) as f64;
        let east = g.west + g.d_lon * (g.cols - 1) as f64;
        for (i, v) in [g.south, north, g.west, east, g.d_lat, g.d_lon]
            .iter()
            .enumerate()
        {
            b[0x30 + 8 * i..0x38 + 8 * i].copy_from_slice(&v.to_le_bytes());
        }
        b[0x60..0x64].copy_from_slice(&(g.rows as i32).to_le_bytes());
        b[0x64..0x68].copy_from_slice(&(g.cols as i32).to_le_bytes());
        b[0x78..0x80].copy_from_slice(&(-999.0f64).to_le_bytes());
        b[0x8e] = 2;
        for r in (0..g.rows).rev() {
            for c in 0..g.cols {
                b.extend(g.values[r * g.cols + c].to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn a_trimble_grid_file_reads_back_with_its_rows_from_the_north() {
        let g = small();
        let bytes = ggf(&g);
        assert_eq!(ggf_name(&bytes[..48]).as_deref(), Some("TEST"));
        assert_eq!(read_ggf(&bytes), Ok(g.clone()));
        assert!(read_ggf(&bytes[..GGF_HEADER + 10]).is_err());
        // The same grid stored from the south edge, with a hole.
        let mut south = bytes[..GGF_HEADER].to_vec();
        south[0x8e] = 1;
        for (i, v) in g.values.iter().enumerate() {
            south.extend(if i == 5 { -999.0f32 } else { *v }.to_le_bytes());
        }
        let read = read_ggf(&south).unwrap();
        assert!((read.separation(-29.75, 152.5).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(read.separation(-29.0, 151.0), None);
        south[0x8e] = 7;
        assert!(read_ggf(&south).is_err());
        assert_eq!(
            read_ggf(b"not a grid at all, not a grid at all, not a grid"),
            Err("not a Trimble grid file".into())
        );
    }

    #[test]
    fn a_gtx_grid_reads_with_its_rows_from_the_south_and_its_holes() {
        let g = small();
        let mut b = Vec::new();
        for v in [g.south, g.west, g.d_lat, g.d_lon] {
            b.extend(v.to_be_bytes());
        }
        b.extend(3i32.to_be_bytes());
        b.extend(4i32.to_be_bytes());
        for (i, v) in g.values.iter().enumerate() {
            let v = if i == 5 { GTX_NO_VALUE } else { *v };
            b.extend(v.to_be_bytes());
        }
        let read = read_gtx(&b, "TEST").unwrap();
        assert!((read.separation(-29.75, 152.5).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(read.separation(-29.0, 151.0), None);
    }

    #[test]
    fn job_geoid_names_match_the_grids_however_the_controller_wrote_them() {
        let m = name_match;
        assert!(m("AUSGeoid2020(Australia)", "AUSGeoid2020(Australia)") > 0);
        assert!(m("AUSGEOID 2020 2017-0908", "AUSGeoid2020(Australia)") > 0);
        assert!(m("Ausgeo09", "ausgeo09") > m("Ausgeo09", "AUSGeoid09 (Australia)"));
        // The same name beats a longer one that starts with it.
        assert!(m("AUSGeoid2020(Australia)v2", "AUSGeoid2020(Australia)v2") > 0);
        assert_eq!(m("AUSGeoid2020(Australia)", "AUSGeoid2020(Australia)v2"), 0);
        // An older model is not a newer one's grid.
        assert_eq!(m("AUSGEOID 2020 2017-0908", "AUSGEOID98 (Australia)"), 0);
        assert_eq!(m("AUSGEOID 2020 2017-0908", "AUSGeoid (Australia)"), 0);
        assert_eq!(m("AUSGeoid09 (Australia)", "AUSGeoid2020(Australia)"), 0);
        assert_eq!(m("", "AUSGeoid2020"), 0);
    }

    #[test]
    fn the_grid_of_a_job_is_found_in_a_folder_by_header_or_file_name() {
        let dir = std::env::temp_dir().join(format!("ocs_geoid_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = small();
        g.name = "AUSGeoid2020(Australia)".into();
        std::fs::write(dir.join("ausgeoid2020.ggf"), ggf(&g)).unwrap();
        g.name = "AUSGeoid2020(Australia)v2".into();
        std::fs::write(dir.join("ausgeoid2020v2.ggf"), ggf(&g)).unwrap();
        std::fs::write(dir.join("egm2008.gtx"), [0u8; 8]).unwrap();
        let found = |n: &str| {
            find_in(&dir, n).map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        };
        assert_eq!(
            found("AUSGeoid2020(Australia)v2").as_deref(),
            Some("ausgeoid2020v2.ggf")
        );
        assert_eq!(
            found("AUSGeoid2020(Australia)").as_deref(),
            Some("ausgeoid2020.ggf")
        );
        assert_eq!(
            found("AUSGEOID 2020 2017-0908").as_deref(),
            Some("ausgeoid2020.ggf")
        );
        assert_eq!(found("EGM2008").as_deref(), Some("egm2008.gtx"));
        assert_eq!(found("Some other geoid"), None);
        let read = read_file(&dir.join("ausgeoid2020.ggf")).unwrap();
        assert_eq!(read.name, "AUSGeoid2020(Australia)");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
