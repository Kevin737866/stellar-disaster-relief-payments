use soroban_sdk::{Env, String, f64};

/// Standardized geographic data representation and conversion utilities.
/// 
/// Internal representation: f64 degrees (WGS84)
/// - Latitude: [-90, 90]
/// - Longitude: [-180, 180]
/// - A wrapped longitude bound uses min_lng > max_lng and covers both sides
///   of the antimeridian.
/// 
/// Storage formats:
/// - Contract storage: GeoPoint (f64 lat, f64 lng)
/// - External APIs: String "lat,lng" (decimal degrees, e.g. `18.5944,-72.3074`) or JSON
/// - Legacy migration: from_scaled_i64(i64) for 1e6 scaled integers

/// Scaling factor for legacy integer coordinate storage (1e6)
pub const COORD_SCALE_FACTOR: i64 = 1_000_000;

/// Maximum valid coordinate values
pub const MAX_LATITUDE: f64 = 90.0;
pub const MIN_LATITUDE: f64 = -90.0;
pub const MAX_LONGITUDE: f64 = 180.0;
pub const MIN_LONGITUDE: f64 = -180.0;

/// Earth's radius in kilometers (WGS84 mean radius)
pub const EARTH_RADIUS_KM: f64 = 6371.0;

/// Shared radius policy for all geographic helpers.
///
/// A radius in kilometers must be finite and non-negative. Zero is valid and
/// means an exact-point query: `is_within_radius` matches only points at zero
/// distance, while `bounding_box` collapses to the center coordinate.
fn validate_radius_km(radius_km: f64) -> Result<f64, String> {
    if !radius_km.is_finite() || radius_km < 0.0 {
        return Err(String::from_str(
            &Env::default(),
            "Radius must be finite and non-negative",
        ));
    }
    Ok(radius_km)
}

/// Standardized geographic point using f64 degrees
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeoPoint {
    pub latitude: f64,
    pub longitude: f64,
}

impl GeoPoint {
    /// Create a new GeoPoint with validation.
    ///
    /// Rejects NaN and positive/negative infinity for both coordinates
    /// before performing range checks.  Valid edge coordinates
    /// (-90/90 latitude, -180/180 longitude) remain accepted.
    pub fn new(latitude: f64, longitude: f64) -> Result<Self, String> {
        if !latitude.is_finite() {
            return Err(String::from_str(&Env::default(), "Latitude must be a finite number (not NaN or infinity)"));
        }
        if !longitude.is_finite() {
            return Err(String::from_str(&Env::default(), "Longitude must be a finite number (not NaN or infinity)"));
        }
        if latitude < MIN_LATITUDE || latitude > MAX_LATITUDE {
            return Err(String::from_str(&Env::default(), "Latitude out of range [-90, 90]"));
        }
        if longitude < MIN_LONGITUDE || longitude > MAX_LONGITUDE {
            return Err(String::from_str(&Env::default(), "Longitude out of range [-180, 180]"));
        }
        Ok(GeoPoint { latitude, longitude })
    }

    /// Create GeoPoint from scaled integer (1e6 = microdegrees)
    /// Used for migration from legacy i64 storage.
    ///
    /// This is the **checked** conversion path: the scaled values are divided
    /// into degrees and then validated through [`GeoPoint::new`], so out-of-range
    /// legacy coordinates are surfaced as an error instead of silently
    /// producing an invalid point (#289).
    ///
    /// Compatibility: callers that need the previous unchecked behaviour (and
    /// accept responsibility for validating the result) can use
    /// [`GeoPoint::from_scaled_i64_unchecked`].
    pub fn from_scaled_i64(lat_scaled: i64, lng_scaled: i64) -> Result<Self, String> {
        let latitude = lat_scaled as f64 / COORD_SCALE_FACTOR as f64;
        let longitude = lng_scaled as f64 / COORD_SCALE_FACTOR as f64;
        Self::new(latitude, longitude)
    }

    /// Checked alias for [`GeoPoint::from_scaled_i64`].
    pub fn from_scaled_i64_checked(lat_scaled: i64, lng_scaled: i64) -> Result<Self, String> {
        Self::from_scaled_i64(lat_scaled, lng_scaled)
    }

    /// Legacy unchecked conversion from scaled integer (1e6 = microdegrees).
    ///
    /// Divides the scaled integers into degrees without applying range
    /// validation. Retained for backward compatibility with migrated callers
    /// that explicitly handle (or accept) out-of-range values; prefer
    /// [`GeoPoint::from_scaled_i64`] for new code (#289).
    pub fn from_scaled_i64_unchecked(lat_scaled: i64, lng_scaled: i64) -> Self {
        GeoPoint {
            latitude: lat_scaled as f64 / COORD_SCALE_FACTOR as f64,
            longitude: lng_scaled as f64 / COORD_SCALE_FACTOR as f64,
        }
    }

    /// Convert to scaled integer for legacy storage compatibility
    pub fn to_scaled_i64(&self) -> (i64, i64) {
        (
            (self.latitude * COORD_SCALE_FACTOR as f64).round() as i64,
            (self.longitude * COORD_SCALE_FACTOR as f64).round() as i64,
        )
    }

    /// Parse the stable `<latitude>,<longitude>` decimal-degree format.
    ///
    /// Accepted input: exactly two comma-separated fields. Each field is an
    /// `f64` decimal number with an optional sign and optional exponent, and
    /// surrounding whitespace is trimmed. NaN and infinity are rejected.
    /// Latitudes must be in [-90, 90] and longitudes in [-180, 180].
    ///
    /// Errors are `"Invalid coordinate format, expected 'lat,lng'"` for a
    /// wrong field count, `"Invalid latitude"` / `"Invalid longitude"` for
    /// unparsable or non-finite fields, and the corresponding range error for
    /// out-of-bounds coordinates.
    pub fn from_string(env: &Env, s: &String) -> Result<Self, String> {
        let str_val = s.to_string();
        // Split without allocating a Vec: exactly two comma-separated fields
        // are accepted, anything else is a format error.
        let mut fields = str_val.split(',');
        let lat_str = match fields.next() {
            Some(v) => v,
            None => return Err(String::from_str(env, "Invalid coordinate format, expected 'lat,lng'")),
        };
        let lng_str = match fields.next() {
            Some(v) => v,
            None => return Err(String::from_str(env, "Invalid coordinate format, expected 'lat,lng'")),
        };
        if fields.next().is_some() {
            return Err(String::from_str(env, "Invalid coordinate format, expected 'lat,lng'"));
        }
        let lat = lat_str.trim().parse::<f64>()
            .map_err(|_| String::from_str(env, "Invalid latitude"))?;
        if !lat.is_finite() {
            return Err(String::from_str(env, "Invalid latitude"));
        }
        let lng = lng_str.trim().parse::<f64>()
            .map_err(|_| String::from_str(env, "Invalid longitude"))?;
        if !lng.is_finite() {
            return Err(String::from_str(env, "Invalid longitude"));
        }
        Self::new(lat, lng)
    }

    /// Format as `<latitude>,<longitude>` decimal degrees.
    ///
    /// Emits Rust's shortest round-trippable `f64` representation for each
    /// field: no surrounding whitespace, exactly one comma, and enough
    /// precision that `from_string` recovers the original coordinates.
    pub fn to_string(&self, env: &Env) -> String {
        String::from_str(env, &format!("{},{}", self.latitude, self.longitude))
    }

    /// Calculate distance to another point using Haversine formula (returns km)
    pub fn distance_to(&self, other: &GeoPoint) -> f64 {
        let r = EARTH_RADIUS_KM;
        let dlat = (other.latitude - self.latitude).to_radians();
        let dlon = (other.longitude - self.longitude).to_radians();
        let a = (dlat / 2.0).sin().powi(2)
            + self.latitude.to_radians().cos() * other.latitude.to_radians().cos()
            * (dlon / 2.0).sin().powi(2);
        let c = 2.0 * a.sqrt().atan2((1.0 - a).sqrt());
        r * c
    }

    /// Check if point is within radius (km) of another point.
    ///
    /// A zero radius matches only points at zero distance. Negative and
    /// non-finite radii return a validation error.
    ///
    /// The boundary is **inclusive**: a point at exactly `radius_km` from
    /// `center` is considered inside (the comparison uses `<=`). This matches
    /// the containment semantics of [`GeofenceZone::contains`].
    pub fn is_within_radius(&self, center: &GeoPoint, radius_km: f64) -> Result<bool, String> {
        let radius_km = validate_radius_km(radius_km)?;
        Ok(self.distance_to(center) <= radius_km)
    }

    /// Calculate bounding box for a radius (returns min_lat, max_lat, min_lng, max_lng).
    ///
    /// A zero radius produces a degenerate box at this point. Negative and
    /// non-finite radii return a validation error.
    pub fn bounding_box(&self, radius_km: f64) -> Result<(f64, f64, f64, f64), String> {
        let radius_km = validate_radius_km(radius_km)?;
        // 1 degree latitude ~= 111 km
        let lat_delta = radius_km / 111.0;
        // 1 degree longitude ~= 111 km * cos(lat)
        let lng_delta = radius_km / (111.0 * self.latitude.to_radians().cos().max(0.1));
        
        Ok((
            (self.latitude - lat_delta).max(MIN_LATITUDE),
            (self.latitude + lat_delta).min(MAX_LATITUDE),
            (self.longitude - lng_delta).max(MIN_LONGITUDE),
            (self.longitude + lng_delta).min(MAX_LONGITUDE),
        ))
    }
}

/// Geographic bounding box for spatial queries.
///
/// Longitude bounds are inclusive. Ordinary intervals have `min_lng <= max_lng`;
/// wrapped intervals have `min_lng > max_lng` and include longitudes greater
/// than or equal to `min_lng` or less than or equal to `max_lng`. This lets
/// callers represent a search crossing the antimeridian without splitting it.
#[derive(Clone, Copy, Debug)]
pub struct GeoBounds {
    /// Inclusive southern latitude bound.
    pub min_lat: f64,
    /// Inclusive northern latitude bound.
    pub max_lat: f64,
    /// Inclusive western longitude bound, or the positive-side edge if wrapped.
    pub min_lng: f64,
    /// Inclusive eastern longitude bound, or the negative-side edge if wrapped.
    pub max_lng: f64,
}

impl GeoBounds {
    /// Construct bounds. Set `min_lng > max_lng` to represent an interval that
    /// wraps across the antimeridian.
    pub fn new(min_lat: f64, max_lat: f64, min_lng: f64, max_lng: f64) -> Self {
        GeoBounds { min_lat, max_lat, min_lng, max_lng }
    }

    /// Create bounds from center point and radius.
    ///
    /// A zero radius produces bounds containing only the center point.
    /// Negative and non-finite radii return a validation error.
    pub fn from_radius(center: &GeoPoint, radius_km: f64) -> Result<Self, String> {
        let (min_lat, max_lat, min_lng, max_lng) = center.bounding_box(radius_km)?;
        Ok(GeoBounds::new(min_lat, max_lat, min_lng, max_lng))
    }

    /// Check if a point is within bounds
    pub fn contains(&self, point: &GeoPoint) -> bool {
        let longitude_in_bounds = if self.min_lng <= self.max_lng {
            point.longitude >= self.min_lng && point.longitude <= self.max_lng
        } else {
            point.longitude >= self.min_lng || point.longitude <= self.max_lng
        };

        point.latitude >= self.min_lat && point.latitude <= self.max_lat
            && longitude_in_bounds
    }

    /// Check if bounds intersect with another bounds
    pub fn intersects(&self, other: &GeoBounds) -> bool {
        let latitude_intersects =
            self.min_lat <= other.max_lat && self.max_lat >= other.min_lat;
        let self_wraps = self.min_lng > self.max_lng;
        let other_wraps = other.min_lng > other.max_lng;
        let longitude_intersects = match (self_wraps, other_wraps) {
            (true, true) => true,
            (true, false) => {
                other.max_lng >= self.min_lng || other.min_lng <= self.max_lng
            }
            (false, true) => {
                self.max_lng >= other.min_lng || self.min_lng <= other.max_lng
            }
            (false, false) => {
                self.min_lng <= other.max_lng && self.max_lng >= other.min_lng
            }
        };

        latitude_intersects && longitude_intersects
    }
}

/// Geofence zone with circular boundary.
///
/// # Boundary Semantics
///
/// The boundary is **inclusive**: a point whose Haversine distance from
/// `center` equals `radius_meters / 1000.0` km is considered inside the
/// zone. The [`contains`](GeofenceZone::contains) method uses `<=` for
/// the comparison, so a point at exactly the configured radius is included.
///
/// # Units
///
/// `radius_meters` is measured in **meters** (not kilometers).
/// Use [`radius_km`](GeofenceZone::radius_km) to obtain the equivalent
/// value in kilometers.
#[derive(Clone, Debug)]
pub struct GeofenceZone {
    pub zone_name: String,
    pub center: GeoPoint,
    pub radius_meters: u32,
    pub is_safe: bool,
}

impl GeofenceZone {
    /// Create a new geofence zone
    pub fn new(zone_name: String, center: GeoPoint, radius_meters: u32, is_safe: bool) -> Self {
        GeofenceZone {
            zone_name,
            center,
            radius_meters,
            is_safe,
        }
    }

    /// Create from legacy scaled integer format
    pub fn from_scaled(env: &Env, zone_name: String, lat_scaled: i64, lng_scaled: i64, radius_meters: u32, is_safe: bool) -> Result<Self, String> {
        let center = GeoPoint::from_scaled_i64(lat_scaled, lng_scaled)?;
        Ok(GeofenceZone {
            zone_name,
            center,
            radius_meters,
            is_safe,
        })
    }

    /// Convert to legacy scaled integer format
    pub fn to_scaled(&self) -> (String, i64, i64, u32, bool) {
        let (lat_scaled, lng_scaled) = self.center.to_scaled_i64();
        (self.zone_name.clone(), lat_scaled, lng_scaled, self.radius_meters, self.is_safe)
    }

    /// Check if a point is within this geofence.
    ///
    /// The boundary is **inclusive**: a point at exactly `radius_meters`
    /// from the center is considered inside. The comparison is
    /// `distance_km <= radius_meters / 1000.0`, where `distance_km` is
    /// the Haversine distance between `center` and `point`.
    pub fn contains(&self, point: &GeoPoint) -> bool {
        self.center.distance_to(point) <= (self.radius_meters as f64 / 1000.0)
    }

    /// Get radius in kilometers
    pub fn radius_km(&self) -> f64 {
        self.radius_meters as f64 / 1000.0
    }
}

/// Address/location string utilities
pub struct GeoFormatter;

impl GeoFormatter {
    /// Format GeoPoint as "lat, lng" (human readable)
    pub fn format_point(point: &GeoPoint, env: &Env) -> String {
        String::from_str(env, &format!("{:.6}, {:.6}", point.latitude, point.longitude))
    }

    /// Format GeoPoint as "lat,lng" (compact for storage/transmission)
    pub fn format_compact(point: &GeoPoint, env: &Env) -> String {
        String::from_str(env, &format!("{:.6},{:.6}", point.latitude, point.longitude))
    }

    /// Parse coordinate string (accepts "lat,lng" or "lat, lng")
    pub fn parse_point(env: &Env, s: &String) -> Result<GeoPoint, String> {
        GeoPoint::from_string(env, s)
    }
}

/// Migration helpers for legacy coordinate formats
pub struct GeoMigration;

impl GeoMigration {
    /// Convert legacy i64 (scaled by 1e6) to GeoPoint
    pub fn from_legacy_i64(lat_scaled: i64, lng_scaled: i64) -> Result<GeoPoint, String> {
        GeoPoint::from_scaled_i64(lat_scaled, lng_scaled)
    }

    /// Convert GeoPoint to legacy i64 (scaled by 1e6)
    pub fn to_legacy_i64(point: &GeoPoint) -> (i64, i64) {
        point.to_scaled_i64()
    }

    /// Convert legacy GeofenceZone to standardized format
    pub fn migrate_geofence(env: &Env, zone_name: String, lat_scaled: i64, lng_scaled: i64, radius_meters: u32, is_safe: bool) -> Result<GeofenceZone, String> {
        GeofenceZone::from_scaled(env, zone_name, lat_scaled, lng_scaled, radius_meters, is_safe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_geopoint_creation() {
        let env = Env::default();
        let point = GeoPoint::new(18.5944, -72.3074).unwrap();
        assert!((point.latitude - 18.5944).abs() < 0.0001);
        assert!((point.longitude - (-72.3074)).abs() < 0.0001);
    }

    #[test]
    fn test_geopoint_validation() {
        let env = Env::default();
        // Invalid latitude
        assert!(GeoPoint::new(91.0, 0.0).is_err());
        assert!(GeoPoint::new(-91.0, 0.0).is_err());
        // Invalid longitude
        assert!(GeoPoint::new(0.0, 181.0).is_err());
        assert!(GeoPoint::new(0.0, -181.0).is_err());
    }

    #[test]
    fn test_scaled_conversion() {
        let point = GeoPoint::new(18.5944, -72.3074).unwrap();
        let (lat_scaled, lng_scaled) = point.to_scaled_i64();
        let restored = GeoPoint::from_scaled_i64(lat_scaled, lng_scaled).unwrap();
        assert!((restored.latitude - point.latitude).abs() < 0.000001);
        assert!((restored.longitude - point.longitude).abs() < 0.000001);
    }

    #[test]
    fn test_haversine_distance() {
        // Port-au-Prince to Cap-Haïtien (~130 km)
        let p1 = GeoPoint::new(18.5944, -72.3074).unwrap();
        let p2 = GeoPoint::new(19.7589, -72.2028).unwrap();
        let distance = p1.distance_to(&p2);
        assert!((distance - 130.0).abs() < 10.0); // Within 10km tolerance
    }

    #[test]
    fn test_bounding_box() {
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();
        let bounds = GeoBounds::from_radius(&center, 10.0).unwrap(); // 10km radius
        assert!(bounds.contains(&center));
        
        let nearby = GeoPoint::new(18.6, -72.3).unwrap();
        assert!(bounds.contains(&nearby));
        
        let far = GeoPoint::new(19.0, -72.0).unwrap();
        assert!(!bounds.contains(&far));
    }

    #[test]
    fn test_is_within_radius_validation() {
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();
        let nearby = GeoPoint::new(18.6, -72.3).unwrap();

        assert!(center.is_within_radius(&center, 0.0).unwrap());
        assert!(!nearby.is_within_radius(&center, 0.0).unwrap());
        assert!(nearby.is_within_radius(&center, 10.0).unwrap());
        assert!(nearby.is_within_radius(&center, -1.0).is_err());
        assert!(nearby.is_within_radius(&center, f64::NAN).is_err());
        assert!(nearby.is_within_radius(&center, f64::INFINITY).is_err());
        assert!(nearby.is_within_radius(&center, f64::NEG_INFINITY).is_err());
    }

    #[test]
    fn test_bounding_box_validation() {
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();

        let zero = center.bounding_box(0.0).unwrap();
        assert_eq!(
            zero,
            (center.latitude, center.latitude, center.longitude, center.longitude)
        );
        let positive = center.bounding_box(10.0).unwrap();
        assert!(positive.0 < center.latitude && positive.1 > center.latitude);
        assert!(positive.2 < center.longitude && positive.3 > center.longitude);
        assert!(center.bounding_box(-1.0).is_err());
        assert!(center.bounding_box(f64::NAN).is_err());
        assert!(center.bounding_box(f64::INFINITY).is_err());
        assert!(center.bounding_box(f64::NEG_INFINITY).is_err());
    }

    #[test]
    fn test_from_radius_validation() {
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();
        let nearby = GeoPoint::new(18.6, -72.3).unwrap();

        let zero = GeoBounds::from_radius(&center, 0.0).unwrap();
        assert!(zero.contains(&center));
        assert!(!zero.contains(&nearby));
        let positive = GeoBounds::from_radius(&center, 10.0).unwrap();
        assert!(positive.contains(&nearby));
        assert!(GeoBounds::from_radius(&center, -1.0).is_err());
        assert!(GeoBounds::from_radius(&center, f64::NAN).is_err());
        assert!(GeoBounds::from_radius(&center, f64::INFINITY).is_err());
        assert!(GeoBounds::from_radius(&center, f64::NEG_INFINITY).is_err());
    }

    #[test]
    fn test_from_string_table() {
        let env = Env::default();
        let cases = [
            ("18.5944,-72.3074", 18.5944, -72.3074),
            ("-18.5944,72.3074", -18.5944, 72.3074),
            ("0,0", 0.0, 0.0),
            ("90,180", MAX_LATITUDE, MAX_LONGITUDE),
            ("-90,-180", MIN_LATITUDE, MIN_LONGITUDE),
            ("  18.5944 , -72.3074  ", 18.5944, -72.3074),
            (
                "18.5944123456789,-72.3074123456789",
                18.5944123456789,
                -72.3074123456789,
            ),
            ("+89.99999999999999,-0.000001", 89.99999999999999, -0.000001),
        ];

        for (input, latitude, longitude) in cases {
            let parsed = GeoPoint::from_string(&env, &String::from_str(&env, input)).unwrap();
            assert_eq!(parsed.latitude, latitude, "input: {}", input);
            assert_eq!(parsed.longitude, longitude, "input: {}", input);
        }
    }

    #[test]
    fn test_to_string_table() {
        let env = Env::default();
        let cases = [
            (18.5944, -72.3074, "18.5944,-72.3074"),
            (-18.5944, 72.3074, "-18.5944,72.3074"),
            (0.0, 0.0, "0,0"),
            (-0.0, -0.0, "-0,-0"),
            (MAX_LATITUDE, MAX_LONGITUDE, "90,180"),
            (MIN_LATITUDE, MIN_LONGITUDE, "-90,-180"),
            (
                18.5944123456789,
                -72.3074123456789,
                "18.5944123456789,-72.3074123456789",
            ),
        ];

        for (latitude, longitude, expected) in cases {
            let point = GeoPoint::new(latitude, longitude).unwrap();
            assert_eq!(point.to_string(&env).to_string(), expected);
        }
    }

    #[test]
    fn test_geo_point_string_round_trip() {
        let env = Env::default();
        let points = [
            GeoPoint::new(18.5944, -72.3074).unwrap(),
            GeoPoint::new(-18.5944, 72.3074).unwrap(),
            GeoPoint::new(0.0, 0.0).unwrap(),
            GeoPoint::new(MAX_LATITUDE, MAX_LONGITUDE).unwrap(),
            GeoPoint::new(MIN_LATITUDE, MIN_LONGITUDE).unwrap(),
            GeoPoint::new(18.5944123456789, -72.3074123456789).unwrap(),
            GeoPoint::new(0.000001, -179.99999999999997).unwrap(),
        ];

        for point in points {
            let encoded = point.to_string(&env);
            let decoded = GeoPoint::from_string(&env, &encoded).unwrap();
            assert_eq!(decoded, point, "encoded: {}", encoded.to_string());
        }
    }

    #[test]
    fn test_from_string_errors() {
        let env = Env::default();
        let cases = [
            ("18.5944", "Invalid coordinate format, expected 'lat,lng'"),
            (
                "18.5944,-72.3074,0",
                "Invalid coordinate format, expected 'lat,lng'",
            ),
            ("", "Invalid coordinate format, expected 'lat,lng'"),
            ("abc,0", "Invalid latitude"),
            ("0,abc", "Invalid longitude"),
            ("18.5944,", "Invalid longitude"),
            (",-72.3074", "Invalid latitude"),
            ("NaN,0", "Invalid latitude"),
            ("0,infinity", "Invalid longitude"),
            ("91,0", "Latitude out of range [-90, 90]"),
            ("0,181", "Longitude out of range [-180, 180]"),
        ];

        for (input, expected_error) in cases {
            let error = GeoPoint::from_string(&env, &String::from_str(&env, input)).unwrap_err();
            assert_eq!(error.to_string(), expected_error, "input: {}", input);
        }
    }

    #[test]
    fn test_geofence_zone() {
        let env = Env::default();
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Camp Alpha"),
            center,
            5000, // 5km
            true
        );
        
        let inside = GeoPoint::new(18.595, -72.307).unwrap();
        let outside = GeoPoint::new(19.0, -72.0).unwrap();
        
        assert!(zone.contains(&inside));
        assert!(!zone.contains(&outside));
    }

    #[test]
    fn test_string_formatting() {
        let env = Env::default();
        let point = GeoPoint::new(18.5944, -72.3074).unwrap();
        let formatted = GeoFormatter::format_compact(&point, &env);
        let parsed = GeoFormatter::parse_point(&env, &formatted).unwrap();
        assert!((parsed.latitude - point.latitude).abs() < 0.000001);
        assert!((parsed.longitude - point.longitude).abs() < 0.000001);
    }

    // ── Boundary inclusion semantics ──────────────────────────────────

    /// A point at exactly the configured radius (distance == radius)
    /// must be considered inside the geofence (inclusive boundary).
    #[test]
    fn test_geofence_boundary_exact_radius_inclusive() {
        let env = Env::default();
        let center = GeoPoint::new(0.0, 0.0).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Origin Zone"),
            center,
            1000, // 1 km = 1000 m
            true,
        );

        // Move along the equator where 1 degree of longitude ≈ 111.0 km.
        // For a 1 km radius, offset in degrees ≈ 1.0 / 111.0.
        let offset_deg = 1.0 / 111.0;
        let on_boundary = GeoPoint::new(0.0, offset_deg).unwrap();

        let dist_km = center.distance_to(&on_boundary);
        let radius_km = zone.radius_km();

        // Verify the point is at approximately the configured radius.
        assert!(
            (dist_km - radius_km).abs() < 0.01,
            "distance {} should be ~{} km",
            dist_km,
            radius_km
        );

        // The boundary is inclusive: a point at exactly the radius is inside.
        assert!(
            zone.contains(&on_boundary),
            "point at exact radius should be included (inclusive boundary)"
        );
    }

    /// A point just inside the radius must be included.
    #[test]
    fn test_geofence_point_just_inside() {
        let env = Env::default();
        let center = GeoPoint::new(0.0, 0.0).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Origin Zone"),
            center,
            1000, // 1 km
            true,
        );

        // Offset slightly less than the radius: 99% of the radius.
        let offset_deg = 0.99 * (1.0 / 111.0);
        let just_inside = GeoPoint::new(0.0, offset_deg).unwrap();

        assert!(
            zone.contains(&just_inside),
            "point just inside the radius should be included"
        );

        // Also verify with is_within_radius helper for consistency.
        let radius_km = zone.radius_km();
        assert!(
            just_inside.is_within_radius(&center, radius_km).unwrap(),
            "is_within_radius must agree with GeofenceZone::contains"
        );
    }

    /// A point just outside the radius must be excluded.
    #[test]
    fn test_geofence_point_just_outside() {
        let env = Env::default();
        let center = GeoPoint::new(0.0, 0.0).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Origin Zone"),
            center,
            1000, // 1 km
            true,
        );

        // Offset slightly more than the radius: 101% of the radius.
        let offset_deg = 1.01 * (1.0 / 111.0);
        let just_outside = GeoPoint::new(0.0, offset_deg).unwrap();

        assert!(
            !zone.contains(&just_outside),
            "point just outside the radius should be excluded"
        );

        // Also verify with is_within_radius helper for consistency.
        let radius_km = zone.radius_km();
        assert!(
            !just_outside.is_within_radius(&center, radius_km).unwrap(),
            "is_within_radius must agree with GeofenceZone::contains"
        );
    }

    /// The center point itself is always inside the geofence (distance == 0).
    #[test]
    fn test_geofence_center_point() {
        let env = Env::default();
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Camp Alpha"),
            center,
            5000,
            true,
        );

        assert!(
            zone.contains(&center),
            "center point should be inside the geofence"
        );
    }

    // ── Unit conversion semantics ──────────────────────────────────────

    /// Verify that radius_meters is correctly converted to kilometers
    /// and that contains() uses the right unit.
    #[test]
    fn test_geofence_radius_unit_conversion() {
        let env = Env::default();
        let center = GeoPoint::new(0.0, 0.0).unwrap();

        // 2000 meters = 2.0 km
        let zone = GeofenceZone::new(
            String::from_str(&env, "Zone 2km"),
            center,
            2000,
            true,
        );

        // radius_km() should return 2.0
        assert!(
            (zone.radius_km() - 2.0).abs() < 1e-9,
            "radius_km() should be 2.0, got {}",
            zone.radius_km()
        );

        // A point at 1.9 km should be inside (1.9 < 2.0 km).
        let offset_deg_1_9km = 1.9 / 111.0;
        let point_1_9km = GeoPoint::new(0.0, offset_deg_1_9km).unwrap();
        assert!(
            zone.contains(&point_1_9km),
            "point at ~1.9 km should be inside a 2 km zone"
        );

        // A point at 2.1 km should be outside (2.1 > 2.0 km).
        let offset_deg_2_1km = 2.1 / 111.0;
        let point_2_1km = GeoPoint::new(0.0, offset_deg_2_1km).unwrap();
        assert!(
            !zone.contains(&point_2_1km),
            "point at ~2.1 km should be outside a 2 km zone"
        );
    }

    /// Verify that contains() and is_within_radius() agree on boundary
    /// behavior — both must be inclusive.
    #[test]
    fn test_contains_and_is_within_radius_agree() {
        let env = Env::default();
        let center = GeoPoint::new(18.5944, -72.3074).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Camp Alpha"),
            center,
            5000, // 5 km
            true,
        );
        let radius_km = zone.radius_km();

        // Inside point
        let inside = GeoPoint::new(18.595, -72.307).unwrap();
        assert_eq!(
            zone.contains(&inside),
            inside.is_within_radius(&center, radius_km).unwrap(),
            "contains and is_within_radius must agree for inside point"
        );

        // Outside point
        let outside = GeoPoint::new(19.0, -72.0).unwrap();
        assert_eq!(
            zone.contains(&outside),
            outside.is_within_radius(&center, radius_km).unwrap(),
            "contains and is_within_radius must agree for outside point"
        );

        // Center point
        assert_eq!(
            zone.contains(&center),
            center.is_within_radius(&center, radius_km).unwrap(),
            "contains and is_within_radius must agree for center point"
        );
    }

    /// Verify that a zero-radius geofence includes only the center point.
    #[test]
    fn test_geofence_zero_radius() {
        let env = Env::default();
        let center = GeoPoint::new(0.0, 0.0).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Point Zone"),
            center,
            0, // 0 m radius
            true,
        );

        // Center itself: distance 0 <= 0 → inside
        assert!(
            zone.contains(&center),
            "center should be inside a zero-radius geofence"
        );

        // Any offset from center: distance > 0 → outside
        let offset = GeoPoint::new(0.001, 0.0).unwrap();
        assert!(
            !zone.contains(&offset),
            "any point away from center should be outside a zero-radius geofence"
        );
    }

    /// Verify that a point on the boundary at a non-equatorial latitude
    /// is also handled inclusively (test with a latitude offset).
    #[test]
    fn test_geofence_boundary_at_non_equatorial_latitude() {
        let env = Env::default();
        let lat = 45.0;
        let center = GeoPoint::new(lat, 0.0).unwrap();
        let zone = GeofenceZone::new(
            String::from_str(&env, "Mid-Latitude Zone"),
            center,
            1000, // 1 km
            true,
        );

        // Along a meridian (latitude offset), 1 degree ≈ 111 km everywhere.
        let offset_deg = 1.0 / 111.0;
        let on_boundary = GeoPoint::new(lat + offset_deg, 0.0).unwrap();

        let dist_km = center.distance_to(&on_boundary);
        let radius_km = zone.radius_km();

        assert!(
            (dist_km - radius_km).abs() < 0.01,
            "distance {} should be ~{} km at lat {}",
            dist_km,
            radius_km,
            lat
        );

        assert!(
            zone.contains(&on_boundary),
            "point at exact radius should be included at non-equatorial latitude"
        );
    }

    // ── Non-finite coordinate rejection ───────────────────────────────────

    #[test]
    fn test_nan_latitude_rejected() {
        assert!(GeoPoint::new(f64::NAN, 0.0).is_err());
    }

    #[test]
    fn test_nan_longitude_rejected() {
        assert!(GeoPoint::new(0.0, f64::NAN).is_err());
    }

    #[test]
    fn test_nan_both_coordinates_rejected() {
        assert!(GeoPoint::new(f64::NAN, f64::NAN).is_err());
    }

    #[test]
    fn test_positive_infinity_latitude_rejected() {
        assert!(GeoPoint::new(f64::INFINITY, 0.0).is_err());
    }

    #[test]
    fn test_negative_infinity_latitude_rejected() {
        assert!(GeoPoint::new(f64::NEG_INFINITY, 0.0).is_err());
    }

    #[test]
    fn test_positive_infinity_longitude_rejected() {
        assert!(GeoPoint::new(0.0, f64::INFINITY).is_err());
    }

    #[test]
    fn test_negative_infinity_longitude_rejected() {
        assert!(GeoPoint::new(0.0, f64::NEG_INFINITY).is_err());
    }

    // ── Valid edge coordinates accepted ────────────────────────────────────

    #[test]
    fn test_max_latitude_accepted() {
        let point = GeoPoint::new(90.0, 0.0).unwrap();
        assert!((point.latitude - 90.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_min_latitude_accepted() {
        let point = GeoPoint::new(-90.0, 0.0).unwrap();
        assert!((point.latitude - (-90.0)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_max_longitude_accepted() {
        let point = GeoPoint::new(0.0, 180.0).unwrap();
        assert!((point.longitude - 180.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_min_longitude_accepted() {
        let point = GeoPoint::new(0.0, -180.0).unwrap();
        assert!((point.longitude - (-180.0)).abs() < f64::EPSILON);
    }

    #[test]
    fn test_all_extrema_combinations_accepted() {
        // All four corner combinations of valid bounds
        assert!(GeoPoint::new(90.0, 180.0).is_ok());
        assert!(GeoPoint::new(90.0, -180.0).is_ok());
        assert!(GeoPoint::new(-90.0, 180.0).is_ok());
        assert!(GeoPoint::new(-90.0, -180.0).is_ok());
    }
}