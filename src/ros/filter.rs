use ipnet::IpNet;

use super::tag::RouteTag;
use super::types::Route;

/// Filter for querying routes.
#[derive(Debug, Clone, Default)]
pub struct RouteFilter {
    /// Match routes whose dst-address falls within this prefix.
    pub within: Option<IpNet>,
    /// Exact dst-address match.
    pub dst_address: Option<IpNet>,
    /// Filter by routing table name.
    pub routing_table: Option<String>,
    /// Filter by gateway (string match).
    pub gateway: Option<String>,
    /// Filter by comment prefix (e.g., "lazydns:" or "lazydns:vpn-split:").
    pub comment_prefix: Option<String>,
    /// Filter by scope pattern (e.g., "vpn-split" or "vpn-*").
    /// Implies comment_prefix "lazydns:".
    pub scope_pattern: Option<String>,
    /// Only static routes (exclude dynamic/connected).
    pub static_only: bool,
}

impl RouteFilter {
    /// Check if a route matches this filter.
    pub fn matches(&self, route: &Route) -> bool {
        if let Some(within) = &self.within {
            if !net_contains(within, &route.dst_address) {
                return false;
            }
        }

        if let Some(dst) = &self.dst_address {
            if route.dst_address != *dst {
                return false;
            }
        }

        if let Some(table) = &self.routing_table {
            if route.routing_table != *table {
                return false;
            }
        }

        if let Some(gw) = &self.gateway {
            if route.gateway.to_string() != *gw {
                return false;
            }
        }

        if let Some(prefix) = &self.comment_prefix {
            if !route
                .comment
                .as_ref()
                .is_some_and(|c| c.starts_with(prefix.as_str()))
            {
                return false;
            }
        }

        if let Some(pattern) = &self.scope_pattern {
            if !route
                .comment
                .as_ref()
                .is_some_and(|c| RouteTag::matches_scope(c, pattern))
            {
                return false;
            }
        }

        true
    }
}

/// Check if `outer` contains `inner` (inner's network is a subnet of outer).
fn net_contains(outer: &IpNet, inner: &IpNet) -> bool {
    outer.contains(&inner.addr()) && outer.prefix_len() <= inner.prefix_len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ros::types::Gateway;

    fn make_route(dst: &str, table: &str, gw: &str, comment: Option<&str>) -> Route {
        Route {
            id: None,
            dst_address: dst.parse().unwrap(),
            gateway: Gateway::parse(gw),
            routing_table: table.to_string(),
            distance: 1,
            scope: None,
            comment: comment.map(String::from),
            disabled: false,
        }
    }

    #[test]
    fn test_empty_filter_matches_all() {
        let filter = RouteFilter::default();
        let route = make_route("10.0.0.0/8", "main", "192.168.1.1", None);
        assert!(filter.matches(&route));
    }

    #[test]
    fn test_within_filter() {
        let filter = RouteFilter {
            within: Some("10.0.0.0/8".parse().unwrap()),
            ..Default::default()
        };
        assert!(filter.matches(&make_route("10.1.0.0/16", "main", "gw", None)));
        assert!(filter.matches(&make_route("10.0.0.1/32", "main", "gw", None)));
        assert!(!filter.matches(&make_route("192.168.0.0/16", "main", "gw", None)));
    }

    #[test]
    fn test_dst_address_filter() {
        let filter = RouteFilter {
            dst_address: Some("10.0.0.0/8".parse().unwrap()),
            ..Default::default()
        };
        assert!(filter.matches(&make_route("10.0.0.0/8", "main", "gw", None)));
        assert!(!filter.matches(&make_route("10.0.0.0/16", "main", "gw", None)));
    }

    #[test]
    fn test_routing_table_filter() {
        let filter = RouteFilter {
            routing_table: Some("vpn".to_string()),
            ..Default::default()
        };
        assert!(filter.matches(&make_route("10.0.0.0/8", "vpn", "gw", None)));
        assert!(!filter.matches(&make_route("10.0.0.0/8", "main", "gw", None)));
    }

    #[test]
    fn test_comment_prefix_filter() {
        let filter = RouteFilter {
            comment_prefix: Some("lazydns:".to_string()),
            ..Default::default()
        };
        assert!(filter.matches(&make_route(
            "10.0.0.0/8",
            "main",
            "gw",
            Some("lazydns:test:foo")
        )));
        assert!(!filter.matches(&make_route(
            "10.0.0.0/8",
            "main",
            "gw",
            Some("manual")
        )));
        assert!(!filter.matches(&make_route("10.0.0.0/8", "main", "gw", None)));
    }

    #[test]
    fn test_scope_pattern_filter() {
        let filter = RouteFilter {
            scope_pattern: Some("vpn-*".to_string()),
            ..Default::default()
        };
        assert!(filter.matches(&make_route(
            "10.0.0.0/8",
            "main",
            "gw",
            Some("lazydns:vpn-split:foo")
        )));
        assert!(filter.matches(&make_route(
            "10.0.0.0/8",
            "main",
            "gw",
            Some("lazydns:vpn-us:bar")
        )));
        assert!(!filter.matches(&make_route(
            "10.0.0.0/8",
            "main",
            "gw",
            Some("lazydns:geo:bar")
        )));
    }

    #[test]
    fn test_combined_filters() {
        let filter = RouteFilter {
            within: Some("10.0.0.0/8".parse().unwrap()),
            routing_table: Some("vpn".to_string()),
            scope_pattern: Some("vpn-split".to_string()),
            ..Default::default()
        };
        // All match
        assert!(filter.matches(&make_route(
            "10.1.0.0/16",
            "vpn",
            "gw",
            Some("lazydns:vpn-split:foo")
        )));
        // Wrong table
        assert!(!filter.matches(&make_route(
            "10.1.0.0/16",
            "main",
            "gw",
            Some("lazydns:vpn-split:foo")
        )));
        // Wrong prefix
        assert!(!filter.matches(&make_route(
            "192.168.0.0/16",
            "vpn",
            "gw",
            Some("lazydns:vpn-split:foo")
        )));
    }
}
