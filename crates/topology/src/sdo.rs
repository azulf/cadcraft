//! Oracle Spatial `SDO_GEOMETRY` serializer for 2D points (`2001`) and polygons (`2003`).

use serde::{Deserialize, Serialize};

use crate::types::Point2;

/// Structured representation of an Oracle Spatial `MDSYS.SDO_GEOMETRY` object.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SdoGeometry {
    pub gtype: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub srid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elem_info: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ordinates: Vec<f64>,
}

impl SdoGeometry {
    /// Construct a 2D point geometry (`SDO_GTYPE = 2001`).
    pub fn point_2001(pt: Point2, srid: Option<u32>) -> Self {
        Self { gtype: 2001, srid, point: Some((pt.x, pt.y)), elem_info: Vec::new(), ordinates: Vec::new() }
    }

    /// Construct a 2D polygon geometry (`SDO_GTYPE = 2003`) with CCW outer ring (`1003`)
    /// and optional CW interior hole rings (`2003`).
    pub fn polygon_2003(outer_ring: &[Point2], holes: &[Vec<Point2>], srid: Option<u32>) -> Self {
        let mut elem_info = Vec::new();
        let mut ordinates = Vec::new();

        let outer = oriented_closed_ring(outer_ring, true);
        if outer.len() >= 4 {
            elem_info.extend([1, 1003, 1]);
            for p in outer {
                ordinates.push(p.x);
                ordinates.push(p.y);
            }
        }

        for hole in holes {
            let ring = oriented_closed_ring(hole, false);
            if ring.len() < 4 {
                continue;
            }
            let offset = (ordinates.len() + 1) as u32;
            elem_info.extend([offset, 2003, 1]);
            for p in ring {
                ordinates.push(p.x);
                ordinates.push(p.y);
            }
        }

        Self { gtype: 2003, srid, point: None, elem_info, ordinates }
    }

    /// Format as an Oracle Spatial SQL constructor expression.
    pub fn to_sql(&self) -> String {
        let srid_sql = self.srid.map_or_else(|| "NULL".into(), |s| s.to_string());
        let pt_sql = match self.point {
            Some((x, y)) => format!("MDSYS.SDO_POINT_TYPE({x:.6}, {y:.6}, NULL)"),
            None => "NULL".into(),
        };
        let elem_sql = if self.elem_info.is_empty() {
            "NULL".into()
        } else {
            let vals: Vec<String> = self.elem_info.iter().map(ToString::to_string).collect();
            format!("MDSYS.SDO_ELEM_INFO_ARRAY({})", vals.join(", "))
        };
        let ord_sql = if self.ordinates.is_empty() {
            "NULL".into()
        } else {
            let vals: Vec<String> = self.ordinates.iter().map(|v| format!("{v:.6}")).collect();
            format!("MDSYS.SDO_ORDINATE_ARRAY({})", vals.join(", "))
        };
        format!("MDSYS.SDO_GEOMETRY({}, {srid_sql}, {pt_sql}, {elem_sql}, {ord_sql})", self.gtype)
    }
}

fn signed_area(ring: &[Point2]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let Some(p1) = ring.get(i) else { continue };
        let Some(p2) = ring.get((i + 1) % n) else { continue };
        sum += p1.x * p2.y - p2.x * p1.y;
    }
    sum * 0.5
}

fn oriented_closed_ring(input: &[Point2], want_ccw: bool) -> Vec<Point2> {
    let mut ring: Vec<Point2> = input.to_vec();
    if let (Some(first), Some(last)) = (ring.first().copied(), ring.last().copied())
        && first.dist(last) <= 1e-9
    {
        ring.pop();
    }
    if ring.len() < 3 {
        return Vec::new();
    }
    let area = signed_area(&ring);
    if (want_ccw && area < 0.0) || (!want_ccw && area > 0.0) {
        ring.reverse();
    }
    if let Some(first) = ring.first().copied() {
        ring.push(first);
    }
    ring
}
