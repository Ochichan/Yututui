use serde::{Deserialize, Serialize};

use crate::personal_state::Rating;

/// user_rating stays i64 so malformed server values survive shadow round-trips unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawServerRating {
    pub user_rating: Option<i64>,
    pub starred: bool,
}

/// Ratings 1 and 5 override star; 2..=4, 0, missing, and malformed values fall back to star.
pub fn map_server_rating(raw: RawServerRating) -> Rating {
    match raw.user_rating {
        Some(1) => Rating::Disliked,
        Some(5) => Rating::Liked,
        _ if raw.starred => Rating::Liked,
        _ => Rating::Neutral,
    }
}

/// Callers must issue setRating then star/unstar in order and verify via readback.
pub fn canonical_server_rating(rating: Rating) -> RawServerRating {
    match rating {
        Rating::Liked => RawServerRating {
            user_rating: Some(5),
            starred: true,
        },
        Rating::Disliked => RawServerRating {
            user_rating: Some(1),
            starred: false,
        },
        Rating::Neutral => RawServerRating {
            user_rating: Some(0),
            starred: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_and_malformed_combination_has_the_fixed_mapping() {
        let cases = [
            (None, false, Rating::Neutral),
            (None, true, Rating::Liked),
            (Some(0), false, Rating::Neutral),
            (Some(0), true, Rating::Liked),
            (Some(1), false, Rating::Disliked),
            (Some(1), true, Rating::Disliked),
            (Some(2), false, Rating::Neutral),
            (Some(2), true, Rating::Liked),
            (Some(3), false, Rating::Neutral),
            (Some(3), true, Rating::Liked),
            (Some(4), false, Rating::Neutral),
            (Some(4), true, Rating::Liked),
            (Some(5), false, Rating::Liked),
            (Some(5), true, Rating::Liked),
            (Some(-1), false, Rating::Neutral),
            (Some(-1), true, Rating::Liked),
            (Some(6), false, Rating::Neutral),
            (Some(6), true, Rating::Liked),
        ];

        for (user_rating, starred, expected) in cases {
            assert_eq!(
                map_server_rating(RawServerRating {
                    user_rating,
                    starred,
                }),
                expected,
                "user_rating={user_rating:?}, starred={starred}"
            );
        }
    }
}
