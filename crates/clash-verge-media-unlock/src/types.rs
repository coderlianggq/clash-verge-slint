// The Slint model only needs the outcome and a short region label. Keep the
// original helper signatures so each upstream probe stays easy to compare.
pub(super) struct UnlockItem {
    pub status: String,
    pub region: Option<String>,
}

impl UnlockItem {
    pub fn checked(_name: &str, status: impl Into<String>, region: Option<String>) -> Self {
        Self {
            status: status.into(),
            region,
        }
    }

    pub fn checked_region(name: &str, status: impl Into<String>, country_code: &str) -> Self {
        Self::checked(name, status, Some(Self::region_label(country_code)))
    }

    pub fn region_label(country_code: &str) -> String {
        // Region codes work with the software renderer even without emoji fonts.
        let code = country_code.trim();
        if (2..=3).contains(&code.len()) && code.bytes().all(|c| c.is_ascii_alphabetic()) {
            code.to_ascii_uppercase()
        } else {
            String::new()
        }
    }
}
