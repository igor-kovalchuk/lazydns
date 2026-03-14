use std::fmt;
use std::net::IpAddr;

use ipnet::IpNet;

use super::error::RosError;
use super::tag::RouteTag;

/// RouterOS internal resource identifier (e.g., "*1A").
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ResourceId(pub String);

impl fmt::Display for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A static route in RouterOS.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    pub id: Option<ResourceId>,
    pub dst_address: IpNet,
    pub gateway: Gateway,
    pub routing_table: String,
    pub distance: u8,
    pub scope: Option<u8>,
    pub comment: Option<String>,
    pub disabled: bool,
}

impl Route {
    /// Parse the RouteTag from this route's comment, if present.
    pub fn tag(&self) -> Option<RouteTag> {
        self.comment.as_deref().and_then(RouteTag::from_comment)
    }
}

/// Gateway target — sum type covering all RouterOS gateway forms.
#[derive(Debug, Clone, PartialEq)]
pub enum Gateway {
    /// Next-hop IP address (most common).
    Address(IpAddr),
    /// Outgoing interface name.
    Interface(String),
    /// IP via interface: "10.0.0.1%ether1" or "10.0.0.1@main".
    AddressWithHint { address: IpAddr, hint: String },
    /// Blackhole — silently drop.
    Blackhole,
    /// Unreachable — return ICMP unreachable.
    Unreachable,
    /// Prohibit — return ICMP prohibited.
    Prohibit,
}

impl fmt::Display for Gateway {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Gateway::Address(addr) => write!(f, "{}", addr),
            Gateway::Interface(iface) => write!(f, "{}", iface),
            Gateway::AddressWithHint { address, hint } => write!(f, "{}%{}", address, hint),
            Gateway::Blackhole => write!(f, "blackhole"),
            Gateway::Unreachable => write!(f, "unreachable"),
            Gateway::Prohibit => write!(f, "prohibit"),
        }
    }
}

impl Gateway {
    /// Parse a gateway string from RouterOS JSON.
    pub fn parse(s: &str) -> Self {
        match s {
            "blackhole" => Gateway::Blackhole,
            "unreachable" => Gateway::Unreachable,
            "prohibit" => Gateway::Prohibit,
            _ => {
                // Try "ip%hint" or "ip@hint" format
                if let Some((addr_str, hint)) =
                    s.split_once('%').or_else(|| s.split_once('@'))
                {
                    if let Ok(addr) = addr_str.parse::<IpAddr>() {
                        return Gateway::AddressWithHint {
                            address: addr,
                            hint: hint.to_string(),
                        };
                    }
                }
                // Try plain IP address
                if let Ok(addr) = s.parse::<IpAddr>() {
                    Gateway::Address(addr)
                } else {
                    Gateway::Interface(s.to_string())
                }
            }
        }
    }
}

/// Routing table definition.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutingTable {
    pub id: Option<ResourceId>,
    pub name: String,
    pub fib: bool,
    pub comment: Option<String>,
}

/// Partial update — only set fields that are Some.
#[derive(Debug, Clone, Default)]
pub struct RouteUpdate {
    pub gateway: Option<Gateway>,
    pub distance: Option<u8>,
    pub scope: Option<u8>,
    pub comment: Option<String>,
    pub disabled: Option<bool>,
    pub routing_table: Option<String>,
}

/// A batch of route operations to apply.
#[derive(Debug, Clone)]
pub enum RouteOp {
    Add(Route),
    Update(ResourceId, RouteUpdate),
    Remove(ResourceId),
}

/// Result of a batch operation.
#[derive(Debug)]
pub struct BatchResult {
    pub succeeded: usize,
    pub failed: Vec<(RouteOp, RosError)>,
    pub total_retries: usize,
}

impl BatchResult {
    pub fn empty() -> Self {
        Self {
            succeeded: 0,
            failed: Vec::new(),
            total_retries: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resource_id_display() {
        let id = ResourceId("*1A".to_string());
        assert_eq!(id.to_string(), "*1A");
    }

    #[test]
    fn test_gateway_parse_ip() {
        assert_eq!(
            Gateway::parse("192.168.1.1"),
            Gateway::Address("192.168.1.1".parse().unwrap())
        );
    }

    #[test]
    fn test_gateway_parse_ipv6() {
        assert_eq!(
            Gateway::parse("::1"),
            Gateway::Address("::1".parse().unwrap())
        );
    }

    #[test]
    fn test_gateway_parse_interface() {
        assert_eq!(
            Gateway::parse("ether1"),
            Gateway::Interface("ether1".to_string())
        );
    }

    #[test]
    fn test_gateway_parse_address_with_hint_percent() {
        let gw = Gateway::parse("10.0.0.1%ether1");
        assert_eq!(
            gw,
            Gateway::AddressWithHint {
                address: "10.0.0.1".parse().unwrap(),
                hint: "ether1".to_string()
            }
        );
    }

    #[test]
    fn test_gateway_parse_address_with_hint_at() {
        let gw = Gateway::parse("10.0.0.1@main");
        assert_eq!(
            gw,
            Gateway::AddressWithHint {
                address: "10.0.0.1".parse().unwrap(),
                hint: "main".to_string()
            }
        );
    }

    #[test]
    fn test_gateway_parse_special() {
        assert_eq!(Gateway::parse("blackhole"), Gateway::Blackhole);
        assert_eq!(Gateway::parse("unreachable"), Gateway::Unreachable);
        assert_eq!(Gateway::parse("prohibit"), Gateway::Prohibit);
    }

    #[test]
    fn test_gateway_display() {
        assert_eq!(Gateway::Address("10.0.0.1".parse().unwrap()).to_string(), "10.0.0.1");
        assert_eq!(Gateway::Interface("ether1".to_string()).to_string(), "ether1");
        assert_eq!(Gateway::Blackhole.to_string(), "blackhole");
        assert_eq!(Gateway::Unreachable.to_string(), "unreachable");
        assert_eq!(Gateway::Prohibit.to_string(), "prohibit");
        assert_eq!(
            Gateway::AddressWithHint {
                address: "10.0.0.1".parse().unwrap(),
                hint: "ether1".to_string()
            }
            .to_string(),
            "10.0.0.1%ether1"
        );
    }

    #[test]
    fn test_route_tag_extraction() {
        let route = Route {
            id: None,
            dst_address: "10.0.0.0/8".parse().unwrap(),
            gateway: Gateway::Blackhole,
            routing_table: "main".to_string(),
            distance: 1,
            scope: None,
            comment: Some("lazydns:vpn-split:netflix.com".to_string()),
            disabled: false,
        };
        let tag = route.tag().unwrap();
        assert_eq!(tag.scope, "vpn-split");
        assert_eq!(tag.key, "netflix.com");
    }

    #[test]
    fn test_route_no_tag() {
        let route = Route {
            id: None,
            dst_address: "10.0.0.0/8".parse().unwrap(),
            gateway: Gateway::Blackhole,
            routing_table: "main".to_string(),
            distance: 1,
            scope: None,
            comment: Some("manual route".to_string()),
            disabled: false,
        };
        assert!(route.tag().is_none());
    }

    #[test]
    fn test_batch_result_empty() {
        let result = BatchResult::empty();
        assert_eq!(result.succeeded, 0);
        assert!(result.failed.is_empty());
        assert_eq!(result.total_retries, 0);
    }
}
