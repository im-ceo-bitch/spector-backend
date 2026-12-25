//! Explicit, auditable semantic crosswalk. Unknown categories cannot auto-link.
use crate::model::Record;

pub(super) fn tag<'a>(r: &'a Record, key: &str) -> Option<&'a str> {
    r.properties
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|v| !v.trim().is_empty())
}

pub(super) fn osm(r: &Record) -> Option<&'static str> {
    let a = match tag(r, "amenity") {
        Some("place_of_worship") if tag(r, "religion") == Some("muslim") => Some("mosque"),
        Some("restaurant") => Some("restaurant"),
        Some("fast_food") => Some("fast_food"),
        Some("cafe") => Some("cafe"),
        Some("hospital") => Some("hospital"),
        Some("clinic") => Some("clinic"),
        Some("dentist") => Some("dentist"),
        Some("pharmacy") => Some("pharmacy"),
        Some("fuel") => Some("fuel"),
        Some("bank") => Some("bank"),
        Some("school") => Some("school"),
        Some("university") => Some("university"),
        Some("college") => Some("college"),
        Some("police") => Some("police"),
        Some("fire_station") => Some("fire_station"),
        Some("library") => Some("library"),
        Some("post_office") => Some("post_office"),
        _ => None,
    };
    let b = match tag(r, "shop") {
        Some("supermarket") => Some("supermarket"),
        Some("convenience") => Some("convenience"),
        Some("clothes") => Some("clothes"),
        Some("bakery") => Some("bakery"),
        Some("mall") => Some("mall"),
        Some("furniture") => Some("furniture"),
        Some("electronics") => Some("electronics"),
        Some("car_repair") => Some("car_repair"),
        Some("hairdresser") => Some("hairdresser"),
        _ => None,
    };
    let c = match tag(r, "tourism") {
        Some("hotel") => Some("hotel"),
        Some("museum") => Some("museum"),
        _ => None,
    };
    let d = match tag(r, "leisure") {
        Some("park") => Some("park"),
        Some("fitness_centre") => Some("gym"),
        _ => None,
    };
    let known: Vec<_> = [a, b, c, d].into_iter().flatten().collect();
    if known
        .first()
        .is_some_and(|first| known.iter().all(|k| k == first))
    {
        known.first().copied()
    } else {
        None
    }
}

pub(super) fn overture(r: &Record) -> Option<&'static str> {
    // Use the specific primary taxonomy rather than broad basic_category.
    let category = r.properties.get("taxonomy")?.get("primary")?.as_str()?;
    Some(match category {
        "muslim_place_of_worship" | "mosque" => "mosque",
        "restaurant"
        | "middle_eastern_restaurant"
        | "indian_restaurant"
        | "pizza_restaurant"
        | "chicken_restaurant" => "restaurant",
        "fast_food_restaurant" | "burger_restaurant" => "fast_food",
        "cafe" | "coffee_shop" => "cafe",
        "hospital" => "hospital",
        "medical_clinic" | "outpatient_care_facility" => "clinic",
        "dental_clinic" => "dentist",
        "pharmacy" => "pharmacy",
        "gas_station" => "fuel",
        "bank_or_credit_union" => "bank",
        "school" => "school",
        "university" => "university",
        "college" => "college",
        "police_station" => "police",
        "fire_station" => "fire_station",
        "library" => "library",
        "post_office" => "post_office",
        "supermarket" => "supermarket",
        "convenience_store" => "convenience",
        "clothing_store" | "womens_clothing_store" | "mens_clothing_store" => "clothes",
        "bakery" => "bakery",
        "shopping_mall" => "mall",
        "furniture_store" => "furniture",
        "electronics_store" => "electronics",
        "automotive_repair" => "car_repair",
        "hair_salon" | "barber" => "hairdresser",
        "hotel" => "hotel",
        "museum" => "museum",
        "park" => "park",
        "gym" => "gym",
        _ => return None,
    })
}
