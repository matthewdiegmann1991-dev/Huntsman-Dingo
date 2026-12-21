#![forbid(unsafe_code)]

pub const MAX_QUERY_LEN: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderHealth {
    Healthy,
    Degraded,
    RateLimited,
    Blocked,
}

impl ProviderHealth {
    pub fn is_routable(self) -> bool {
        matches!(self, Self::Healthy | Self::Degraded)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub terms: Vec<String>,
    pub site: Option<String>,
    pub filetype: Option<String>,
    pub inurl: Option<String>,
    pub intitle: Option<String>,
    pub exclude: Vec<String>,
}

impl SearchQuery {
    pub fn render(&self) -> Result<String, &'static str> {
        let mut parts = Vec::new();
        for t in &self.terms {
            let v = t.trim();
            if !v.is_empty() {
                parts.push(v.to_string());
            }
        }
        if let Some(site) = &self.site {
            let v = site.trim();
            if !v.is_empty() {
                parts.push(format!("site:{v}"));
            }
        }
        if let Some(ft) = &self.filetype {
            let v = ft.trim();
            if !v.is_empty() {
                parts.push(format!("filetype:{v}"));
            }
        }
        if let Some(iu) = &self.inurl {
            let v = iu.trim();
            if !v.is_empty() {
                parts.push(format!("inurl:{v}"));
            }
        }
        if let Some(it) = &self.intitle {
            let v = it.trim();
            if !v.is_empty() {
                parts.push(format!("intitle:{v}"));
            }
        }
        for ex in &self.exclude {
            let v = ex.trim();
            if !v.is_empty() {
                parts.push(format!("-{v}"));
            }
        }
        if parts.is_empty() {
            return Err("search query must contain at least one term or operator");
        }
        let rendered = parts.join(" ");
        if rendered.len() > MAX_QUERY_LEN {
            return Err("search query exceeds max length");
        }
        if rendered.chars().any(char::is_control) {
            return Err("search query contains control characters");
        }
        Ok(rendered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_typed_query_with_operators() {
        let q = SearchQuery {
            terms: vec!["unclaimed money".to_string()],
            site: Some("gov.au".to_string()),
            filetype: Some("pdf".to_string()),
            exclude: vec!["login".to_string()],
            ..SearchQuery::default()
        };
        assert_eq!(
            q.render().ok().as_deref(),
            Some("unclaimed money site:gov.au filetype:pdf -login")
        );
    }

    #[test]
    fn rejects_empty_oversized_and_control_queries() {
        assert!(SearchQuery::default().render().is_err());
        let bad_ctrl = SearchQuery {
            terms: vec!["abc\ndef".to_string()],
            ..SearchQuery::default()
        };
        assert!(bad_ctrl.render().is_err());
        let big = SearchQuery {
            terms: vec!["a".repeat(MAX_QUERY_LEN + 1)],
            ..SearchQuery::default()
        };
        assert!(big.render().is_err());
    }

    #[test]
    fn provider_health_excludes_blocked_and_rate_limited() {
        assert!(ProviderHealth::Healthy.is_routable());
        assert!(ProviderHealth::Degraded.is_routable());
        assert!(!ProviderHealth::RateLimited.is_routable());
        assert!(!ProviderHealth::Blocked.is_routable());
    }
}
