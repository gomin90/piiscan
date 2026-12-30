//! Geo-location detector: coordinate pairs and high-precision single values.
use super::checksums::bounded_find_iter;
use super::types::{hint_keywords, CellContext, Finding, PiiType, VerdictSource};

fn mk(pii: PiiType, confidence: f64, detail: &str, span: Option<(usize, usize)>) -> Finding {
    Finding {
        pii_type: pii,
        confidence,
        source: VerdictSource::Rule,
        detail: detail.to_string(),
        span,
    }
}

pub struct GeoDetector;

impl super::Detector for GeoDetector {
    fn id(&self) -> &'static str {
        "geo"
    }
    fn pii_type(&self) -> PiiType {
        PiiType::GeoLocation
    }
    fn detect(&self, value: &str, ctx: &CellContext) -> Vec<Finding> {
        let hinted = ctx.column_matches(hint_keywords(PiiType::GeoLocation));
        let mut out = Vec::new();

        static PAIR: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let pair = PAIR.get_or_init(|| {
            regex::Regex::new(r"(-?\d{1,2}\.\d{4,})\s*[,;/ ]\s*(-?\d{1,3}\.\d{4,})").unwrap()
        });
        if let Some(m) = pair.captures(value) {
            let lat: f64 = m
                .get(1)
                .map(|x| x.as_str())
                .unwrap_or("")
                .parse()
                .unwrap_or(f64::NAN);
            let lon: f64 = m
                .get(2)
                .map(|x| x.as_str())
                .unwrap_or("")
                .parse()
                .unwrap_or(f64::NAN);
            if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) {
                let conf = if hinted { 0.92 } else { 0.85 };
                out.push(mk(
                    PiiType::GeoLocation,
                    conf,
                    "lat_lon_pair",
                    m.get(0).map(|g| (g.start(), g.end())),
                ));
                return out;
            }
        }

        // A lone decimal is not enough evidence of a coordinate: timestamps
        // contain fractional seconds that also fall in the latitude range.
        // Require explicit coordinate metadata or a labelled value.
        let lower = value.to_lowercase();
        let value_hint = [
            "위도",
            "경도",
            "좌표",
            "latitude",
            "longitude",
            "lat:",
            "lon:",
            "gps",
        ]
        .iter()
        .any(|keyword| lower.contains(keyword));
        if !hinted && !value_hint {
            return out;
        }

        // Single high-precision value in a lat/lon range.
        static SINGLE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let single = SINGLE.get_or_init(|| regex::Regex::new(r"-?\d{1,3}\.\d{4,}").unwrap());
        // Look-around replacement: reject matches adjacent to digits or dots.
        for m in bounded_find_iter(single, value, |c| c.is_ascii_digit() || c == '.') {
            let v: f64 = m.as_str().parse().unwrap_or(f64::NAN);
            let in_lat = (-90.0..=90.0).contains(&v);
            let in_lon = (-180.0..=180.0).contains(&v);
            if (in_lat || in_lon) && v.fract().abs() > 1e-4 {
                let conf = if hinted { 0.8 } else { 0.55 };
                out.push(mk(
                    PiiType::GeoLocation,
                    conf,
                    "high_precision_coord",
                    Some((m.start(), m.end())),
                ));
            }
        }
        out
    }
}

pub fn detectors() -> Vec<Box<dyn super::Detector>> {
    vec![Box::new(GeoDetector)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Detector;

    #[test]
    fn pairs_and_singles() {
        let d = GeoDetector;
        let f = d.detect("37.5665, 126.9780", &CellContext::default());
        assert_eq!(f.len(), 1);
        assert!(f[0].confidence >= 0.85);
        let f2 = d.detect("126.9780", &CellContext::new("t", "위도"));
        assert!(!f2.is_empty());
        // Plain integers are not coords.
        assert!(d.detect("37", &CellContext::new("t", "위도")).is_empty());
    }

    #[test]
    fn timestamp_fraction_and_unhinted_decimal_are_not_coordinates() {
        let d = GeoDetector;
        assert!(d
            .detect(
                "2025-09-22 19:56:31.603727",
                &CellContext::new("t", "created_at")
            )
            .is_empty());
        assert!(d
            .detect("37.5665", &CellContext::new("t", "notes"))
            .is_empty());
        assert!(!d
            .detect("위도 37.5665", &CellContext::new("t", "notes"))
            .is_empty());
    }
}
