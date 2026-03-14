use ipnet::IpNet;
use serde::{Deserialize, Serialize};

use super::types::{Gateway, ResourceId, Route, RoutingTable};

/// RouterOS JSON representation of a route.
/// All values are strings because RouterOS returns everything as strings.
#[derive(Debug, Deserialize)]
pub struct RosRouteJson {
    #[serde(rename = ".id")]
    pub id: String,
    #[serde(rename = "dst-address")]
    pub dst_address: String,
    #[serde(default)]
    pub gateway: Option<String>,
    #[serde(rename = "routing-table", default = "default_table")]
    pub routing_table: String,
    #[serde(default = "default_distance")]
    pub distance: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default = "default_false")]
    pub disabled: String,
    #[serde(default = "default_false")]
    pub dynamic: String,
}

fn default_table() -> String {
    "main".to_string()
}

fn default_distance() -> String {
    "1".to_string()
}

fn default_false() -> String {
    "false".to_string()
}

impl RosRouteJson {
    /// Convert from RouterOS JSON to our domain type.
    pub fn into_route(self) -> Result<Route, String> {
        let dst_address: IpNet = self
            .dst_address
            .parse()
            .map_err(|e| format!("invalid dst-address '{}': {}", self.dst_address, e))?;

        let gateway = self
            .gateway
            .as_deref()
            .map(Gateway::parse)
            .unwrap_or(Gateway::Blackhole);

        let distance: u8 = self
            .distance
            .parse()
            .map_err(|e| format!("invalid distance '{}': {}", self.distance, e))?;

        let scope = self
            .scope
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<u8>())
            .transpose()
            .map_err(|e| format!("invalid scope: {}", e))?;

        let disabled = bool_from_ros_string(&self.disabled);

        Ok(Route {
            id: Some(ResourceId(self.id)),
            dst_address,
            gateway,
            routing_table: self.routing_table,
            distance,
            scope,
            comment: self.comment,
            disabled,
        })
    }

    /// Whether this is a dynamic (non-static) route.
    pub fn is_dynamic(&self) -> bool {
        bool_from_ros_string(&self.dynamic)
    }
}

/// RouterOS JSON representation for adding/updating a route.
#[derive(Debug, Serialize)]
pub struct RosRouteRequest {
    #[serde(rename = "dst-address")]
    pub dst_address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    #[serde(rename = "routing-table", skip_serializing_if = "Option::is_none")]
    pub routing_table: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<String>,
}

impl From<&Route> for RosRouteRequest {
    fn from(route: &Route) -> Self {
        Self {
            dst_address: route.dst_address.to_string(),
            gateway: Some(route.gateway.to_string()),
            routing_table: Some(route.routing_table.clone()),
            distance: Some(route.distance.to_string()),
            scope: route.scope.map(|s| s.to_string()),
            comment: route.comment.clone(),
            disabled: Some(ros_bool(route.disabled)),
        }
    }
}

/// RouterOS JSON representation for a partial route update.
#[derive(Debug, Serialize)]
pub struct RosRouteUpdateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    #[serde(rename = "routing-table", skip_serializing_if = "Option::is_none")]
    pub routing_table: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<String>,
}

impl From<&super::types::RouteUpdate> for RosRouteUpdateRequest {
    fn from(patch: &super::types::RouteUpdate) -> Self {
        Self {
            gateway: patch.gateway.as_ref().map(|g| g.to_string()),
            routing_table: patch.routing_table.clone(),
            distance: patch.distance.map(|d| d.to_string()),
            scope: patch.scope.map(|s| s.to_string()),
            comment: patch.comment.clone(),
            disabled: patch.disabled.map(ros_bool),
        }
    }
}

/// RouterOS JSON for the add-route response.
///
/// RouterOS v7 may return either `{"ret": "*ID"}` or the full route object
/// with `{".id": "*ID", ...}`. This struct handles both formats.
#[derive(Debug, Deserialize)]
pub struct RosAddResponse {
    /// Present when RouterOS returns `{"ret": "*ID"}`
    #[serde(default)]
    pub ret: Option<String>,
    /// Present when RouterOS returns the full route object
    #[serde(rename = ".id", default)]
    pub dot_id: Option<String>,
}

impl RosAddResponse {
    /// Extract the resource ID from whichever field is present.
    pub fn id(&self) -> Option<&str> {
        self.ret.as_deref().or(self.dot_id.as_deref())
    }
}

/// RouterOS JSON representation for a routing table.
#[derive(Debug, Deserialize)]
pub struct RosTableJson {
    #[serde(rename = ".id")]
    pub id: String,
    pub name: String,
    #[serde(default = "default_false")]
    pub fib: String,
    #[serde(default)]
    pub comment: Option<String>,
}

impl RosTableJson {
    pub fn into_table(self) -> RoutingTable {
        RoutingTable {
            id: Some(ResourceId(self.id)),
            name: self.name,
            fib: bool_from_ros_string(&self.fib),
            comment: self.comment,
        }
    }
}

/// RouterOS JSON request for creating a routing table.
#[derive(Debug, Serialize)]
pub struct RosTableRequest {
    pub name: String,
    pub fib: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

impl From<&RoutingTable> for RosTableRequest {
    fn from(table: &RoutingTable) -> Self {
        Self {
            name: table.name.clone(),
            fib: ros_bool(table.fib),
            comment: table.comment.clone(),
        }
    }
}

/// RouterOS error response body.
#[derive(Debug, Deserialize)]
pub struct RosErrorResponse {
    #[serde(default)]
    pub error: Option<u16>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

/// Parse RouterOS "true"/"false" strings.
fn bool_from_ros_string(s: &str) -> bool {
    s == "true"
}

/// Convert bool to RouterOS string.
fn ros_bool(b: bool) -> String {
    if b { "true" } else { "false" }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deserialize_route_json() {
        let json = r#"{
            ".id": "*1A",
            "dst-address": "10.0.0.0/8",
            "gateway": "192.168.1.1",
            "routing-table": "main",
            "distance": "1",
            "scope": "30",
            "comment": "lazydns:managed",
            "disabled": "false",
            "dynamic": "false"
        }"#;

        let ros: RosRouteJson = serde_json::from_str(json).unwrap();
        assert_eq!(ros.id, "*1A");
        assert_eq!(ros.dst_address, "10.0.0.0/8");
        assert!(!ros.is_dynamic());

        let route = ros.into_route().unwrap();
        assert_eq!(route.id, Some(ResourceId("*1A".to_string())));
        assert_eq!(route.dst_address, "10.0.0.0/8".parse::<IpNet>().unwrap());
        assert_eq!(route.distance, 1);
        assert!(!route.disabled);
    }

    #[test]
    fn test_deserialize_dynamic_route() {
        let json = r#"{
            ".id": "*2",
            "dst-address": "0.0.0.0/0",
            "gateway": "192.168.1.1",
            "dynamic": "true",
            "disabled": "false"
        }"#;

        let ros: RosRouteJson = serde_json::from_str(json).unwrap();
        assert!(ros.is_dynamic());
    }

    #[test]
    fn test_serialize_route_request() {
        let route = Route {
            id: None,
            dst_address: "10.0.0.0/24".parse().unwrap(),
            gateway: Gateway::Address("192.168.1.1".parse().unwrap()),
            routing_table: "vpn".to_string(),
            distance: 5,
            scope: None,
            comment: Some("lazydns:test:example".to_string()),
            disabled: false,
        };

        let req = RosRouteRequest::from(&route);
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["dst-address"], "10.0.0.0/24");
        assert_eq!(json["gateway"], "192.168.1.1");
        assert_eq!(json["routing-table"], "vpn");
        assert_eq!(json["distance"], "5");
        assert_eq!(json["comment"], "lazydns:test:example");
        assert_eq!(json["disabled"], "false");
        // scope should be absent (skip_serializing_if)
        assert!(json.get("scope").is_none());
    }

    #[test]
    fn test_serialize_update_request_partial() {
        let patch = super::super::types::RouteUpdate {
            gateway: Some(Gateway::Blackhole),
            distance: None,
            scope: None,
            comment: None,
            disabled: None,
            routing_table: None,
        };

        let req = RosRouteUpdateRequest::from(&patch);
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["gateway"], "blackhole");
        // All None fields should be absent
        assert!(json.get("distance").is_none());
        assert!(json.get("routing-table").is_none());
    }

    #[test]
    fn test_deserialize_table_json() {
        let json = r#"{
            ".id": "*5",
            "name": "vpn",
            "fib": "true",
            "comment": "VPN routing table"
        }"#;

        let ros: RosTableJson = serde_json::from_str(json).unwrap();
        let table = ros.into_table();
        assert_eq!(table.name, "vpn");
        assert!(table.fib);
        assert_eq!(table.comment, Some("VPN routing table".to_string()));
    }

    #[test]
    fn test_deserialize_add_response_ret() {
        let json = r#"{"ret": "*1B"}"#;
        let resp: RosAddResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.id(), Some("*1B"));
    }

    #[test]
    fn test_deserialize_add_response_dot_id() {
        // RouterOS 7.18 returns full object with .id
        let json = r#"{".id": "*2C", "dst-address": "10.0.0.0/8", "gateway": "192.168.1.1"}"#;
        let resp: RosAddResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.id(), Some("*2C"));
    }

    #[test]
    fn test_deserialize_minimal_route() {
        // RouterOS sometimes omits optional fields
        let json = r#"{
            ".id": "*3",
            "dst-address": "192.168.0.0/16"
        }"#;

        let ros: RosRouteJson = serde_json::from_str(json).unwrap();
        let route = ros.into_route().unwrap();
        assert_eq!(route.routing_table, "main");
        assert_eq!(route.distance, 1);
        assert!(!route.disabled);
        assert!(route.comment.is_none());
    }
}
