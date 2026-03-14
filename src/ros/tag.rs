/// Structured comment tag for route ownership and synchronization.
///
/// Encoded in the route's comment field as: `lazydns:<scope>:<key>`
///
/// Examples:
///   "lazydns:vpn-split:netflix.com"        — route created by vpn-split rule for netflix.com
///   "lazydns:geo-routing:AS13335"          — route for Cloudflare's AS
///   "lazydns:vpn-split:10.0.0.0/8"        — static CIDR route from a rule
///
/// The tag serves as the identity for sync: two routes with the same
/// (scope, key, dst_address) are considered the same logical route.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RouteTag {
    /// Namespace/rule that owns this route (e.g., "vpn-split", "geo-routing").
    pub scope: String,
    /// Domain, ASN, CIDR, or other identifier that caused this route.
    pub key: String,
}

impl RouteTag {
    pub fn new(scope: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            scope: scope.into(),
            key: key.into(),
        }
    }

    /// Encode to RouterOS comment string: "lazydns:<scope>:<key>".
    pub fn to_comment(&self) -> String {
        format!("lazydns:{}:{}", self.scope, self.key)
    }

    /// Parse from RouterOS comment string. Returns None if not a lazydns tag.
    pub fn from_comment(comment: &str) -> Option<Self> {
        let rest = comment.strip_prefix("lazydns:")?;
        let (scope, key) = rest.split_once(':')?;
        if scope.is_empty() || key.is_empty() {
            return None;
        }
        Some(Self {
            scope: scope.to_string(),
            key: key.to_string(),
        })
    }

    /// Check if a comment belongs to a given scope (pattern match).
    /// Supports exact match ("vpn-split") and glob suffix ("vpn-*").
    pub fn matches_scope(comment: &str, scope_pattern: &str) -> bool {
        let Some(tag) = Self::from_comment(comment) else {
            return false;
        };
        if let Some(prefix) = scope_pattern.strip_suffix('*') {
            tag.scope.starts_with(prefix)
        } else {
            tag.scope == scope_pattern
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_roundtrip() {
        let tag = RouteTag::new("vpn-split", "netflix.com");
        let comment = tag.to_comment();
        assert_eq!(comment, "lazydns:vpn-split:netflix.com");
        let parsed = RouteTag::from_comment(&comment).unwrap();
        assert_eq!(parsed, tag);
    }

    #[test]
    fn test_from_comment_not_lazydns() {
        assert!(RouteTag::from_comment("manual route").is_none());
        assert!(RouteTag::from_comment("other:prefix:value").is_none());
    }

    #[test]
    fn test_from_comment_missing_parts() {
        assert!(RouteTag::from_comment("lazydns:").is_none());
        assert!(RouteTag::from_comment("lazydns:scope").is_none());
        assert!(RouteTag::from_comment("lazydns::key").is_none());
        assert!(RouteTag::from_comment("lazydns:scope:").is_none());
    }

    #[test]
    fn test_from_comment_with_colons_in_key() {
        // Key can contain colons (e.g., IPv6 address)
        let tag = RouteTag::from_comment("lazydns:scope:2001:db8::1").unwrap();
        assert_eq!(tag.scope, "scope");
        // split_once only splits on the first colon after scope
        assert_eq!(tag.key, "2001:db8::1");
    }

    #[test]
    fn test_matches_scope_exact() {
        assert!(RouteTag::matches_scope("lazydns:vpn-split:foo", "vpn-split"));
        assert!(!RouteTag::matches_scope("lazydns:vpn-us:foo", "vpn-split"));
    }

    #[test]
    fn test_matches_scope_glob() {
        assert!(RouteTag::matches_scope("lazydns:vpn-split:foo", "vpn-*"));
        assert!(RouteTag::matches_scope("lazydns:vpn-us:foo", "vpn-*"));
        assert!(!RouteTag::matches_scope("lazydns:geo-routing:bar", "vpn-*"));
    }

    #[test]
    fn test_matches_scope_all_glob() {
        // "*" matches everything
        assert!(RouteTag::matches_scope("lazydns:anything:foo", "*"));
    }

    #[test]
    fn test_matches_scope_non_lazydns() {
        assert!(!RouteTag::matches_scope("manual route", "vpn-split"));
    }
}
