use std::collections::HashMap;

use ipnet::IpNet;

use super::tag::RouteTag;
use super::types::{Gateway, ResourceId, Route, RouteOp, RouteUpdate};

/// Desired route state — what lazydns wants on the router.
/// No ResourceId (we don't know the router's internal ID until we fetch).
#[derive(Debug, Clone)]
pub struct DesiredRoute {
    pub dst_address: IpNet,
    pub gateway: Gateway,
    pub routing_table: String,
    pub distance: u8,
    pub tag: RouteTag,
}

/// Computed sync plan — the diff between desired and actual.
#[derive(Debug)]
pub struct SyncPlan {
    /// Routes to add (exist in desired but not on router).
    pub to_add: Vec<DesiredRoute>,
    /// Routes to update (exist on both but differ in gateway/distance/table).
    pub to_update: Vec<(ResourceId, RouteUpdate)>,
    /// Routes to remove (exist on router but not in desired set).
    pub to_remove: Vec<ResourceId>,
    /// Routes already in sync (no action needed).
    pub unchanged: usize,
}

impl SyncPlan {
    /// True if no changes are needed.
    pub fn is_empty(&self) -> bool {
        self.to_add.is_empty() && self.to_update.is_empty() && self.to_remove.is_empty()
    }

    /// Convert the plan into a batch of RouteOps for apply_batch().
    pub fn into_ops(self) -> Vec<RouteOp> {
        let mut ops = Vec::with_capacity(
            self.to_add.len() + self.to_update.len() + self.to_remove.len(),
        );

        for id in self.to_remove {
            ops.push(RouteOp::Remove(id));
        }

        for (id, patch) in self.to_update {
            ops.push(RouteOp::Update(id, patch));
        }

        for desired in self.to_add {
            ops.push(RouteOp::Add(Route {
                id: None,
                dst_address: desired.dst_address,
                gateway: desired.gateway,
                routing_table: desired.routing_table,
                distance: desired.distance,
                scope: None,
                comment: Some(desired.tag.to_comment()),
                disabled: false,
            }));
        }

        ops
    }
}

/// Identity key for matching desired and actual routes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RouteIdentity {
    scope: String,
    key: String,
    dst_address: IpNet,
}

/// Computes the diff between desired routes and actual routes on the router.
pub struct Reconciler;

impl Reconciler {
    /// Compute a sync plan for a given scope.
    ///
    /// # Arguments
    /// - `desired`: the routes lazydns wants on the router
    /// - `actual`: routes currently on the router (should be pre-filtered to the relevant scope)
    pub fn plan(desired: &[DesiredRoute], actual: &[Route]) -> SyncPlan {
        // Index actual routes by identity
        let mut actual_map: HashMap<RouteIdentity, &Route> = HashMap::new();
        for route in actual {
            if let Some(tag) = route.tag() {
                let identity = RouteIdentity {
                    scope: tag.scope,
                    key: tag.key,
                    dst_address: route.dst_address,
                };
                actual_map.insert(identity, route);
            }
        }

        let mut to_add = Vec::new();
        let mut to_update = Vec::new();
        let mut unchanged = 0;

        // Track which actual routes were matched
        let mut matched_identities = std::collections::HashSet::new();

        for d in desired {
            let identity = RouteIdentity {
                scope: d.tag.scope.clone(),
                key: d.tag.key.clone(),
                dst_address: d.dst_address,
            };

            if let Some(actual_route) = actual_map.get(&identity) {
                matched_identities.insert(identity);
                let actual_id = actual_route
                    .id
                    .as_ref()
                    .expect("actual route must have id");

                // Check if update needed
                let needs_update = actual_route.gateway != d.gateway
                    || actual_route.distance != d.distance
                    || actual_route.routing_table != d.routing_table;

                if needs_update {
                    let mut patch = RouteUpdate::default();
                    if actual_route.gateway != d.gateway {
                        patch.gateway = Some(d.gateway.clone());
                    }
                    if actual_route.distance != d.distance {
                        patch.distance = Some(d.distance);
                    }
                    if actual_route.routing_table != d.routing_table {
                        patch.routing_table = Some(d.routing_table.clone());
                    }
                    to_update.push((actual_id.clone(), patch));
                } else {
                    unchanged += 1;
                }
            } else {
                to_add.push(d.clone());
            }
        }

        // Actual routes not matched → remove
        let to_remove: Vec<ResourceId> = actual_map
            .into_iter()
            .filter(|(identity, _)| !matched_identities.contains(identity))
            .filter_map(|(_, route)| route.id.clone())
            .collect();

        SyncPlan {
            to_add,
            to_update,
            to_remove,
            unchanged,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn desired(dst: &str, gw: &str, scope: &str, key: &str) -> DesiredRoute {
        DesiredRoute {
            dst_address: dst.parse().unwrap(),
            gateway: Gateway::Address(gw.parse::<IpAddr>().unwrap()),
            routing_table: "vpn".to_string(),
            distance: 1,
            tag: RouteTag::new(scope, key),
        }
    }

    fn actual(id: &str, dst: &str, gw: &str, scope: &str, key: &str) -> Route {
        Route {
            id: Some(ResourceId(id.to_string())),
            dst_address: dst.parse().unwrap(),
            gateway: Gateway::Address(gw.parse::<IpAddr>().unwrap()),
            routing_table: "vpn".to_string(),
            distance: 1,
            scope: None,
            comment: Some(RouteTag::new(scope, key).to_comment()),
            disabled: false,
        }
    }

    #[test]
    fn test_all_new() {
        let desired = vec![
            desired("10.0.0.0/24", "192.168.1.1", "test", "a"),
            desired("10.0.1.0/24", "192.168.1.1", "test", "b"),
        ];
        let actual = vec![];

        let plan = Reconciler::plan(&desired, &actual);
        assert_eq!(plan.to_add.len(), 2);
        assert!(plan.to_update.is_empty());
        assert!(plan.to_remove.is_empty());
        assert_eq!(plan.unchanged, 0);
    }

    #[test]
    fn test_all_unchanged() {
        let d = vec![desired("10.0.0.0/24", "192.168.1.1", "test", "a")];
        let a = vec![actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "a")];

        let plan = Reconciler::plan(&d, &a);
        assert!(plan.to_add.is_empty());
        assert!(plan.to_update.is_empty());
        assert!(plan.to_remove.is_empty());
        assert_eq!(plan.unchanged, 1);
        assert!(plan.is_empty());
    }

    #[test]
    fn test_remove_stale() {
        let d = vec![];
        let a = vec![
            actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "a"),
            actual("*2", "10.0.1.0/24", "192.168.1.1", "test", "b"),
        ];

        let plan = Reconciler::plan(&d, &a);
        assert!(plan.to_add.is_empty());
        assert!(plan.to_update.is_empty());
        assert_eq!(plan.to_remove.len(), 2);
    }

    #[test]
    fn test_update_gateway() {
        let d = vec![desired("10.0.0.0/24", "10.0.0.1", "test", "a")];
        let a = vec![actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "a")];

        let plan = Reconciler::plan(&d, &a);
        assert!(plan.to_add.is_empty());
        assert_eq!(plan.to_update.len(), 1);
        assert!(plan.to_remove.is_empty());
        assert_eq!(plan.unchanged, 0);

        let (id, patch) = &plan.to_update[0];
        assert_eq!(id.0, "*1");
        assert!(patch.gateway.is_some());
        assert!(patch.distance.is_none()); // unchanged
    }

    #[test]
    fn test_mixed_operations() {
        let d = vec![
            desired("10.0.0.0/24", "192.168.1.1", "test", "keep"),
            desired("10.0.1.0/24", "10.0.0.1", "test", "update"),
            desired("10.0.2.0/24", "192.168.1.1", "test", "new"),
        ];
        let a = vec![
            actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "keep"),
            actual("*2", "10.0.1.0/24", "192.168.1.1", "test", "update"),
            actual("*3", "10.0.3.0/24", "192.168.1.1", "test", "stale"),
        ];

        let plan = Reconciler::plan(&d, &a);
        assert_eq!(plan.to_add.len(), 1);
        assert_eq!(plan.to_update.len(), 1);
        assert_eq!(plan.to_remove.len(), 1);
        assert_eq!(plan.unchanged, 1);
    }

    #[test]
    fn test_one_domain_many_routes() {
        // Same scope+key, different dst_address
        let d = vec![
            desired("23.246.0.0/18", "10.0.0.1", "vpn-split", "netflix.com"),
            desired("198.38.96.0/19", "10.0.0.1", "vpn-split", "netflix.com"),
        ];
        let a = vec![actual(
            "*1",
            "23.246.0.0/18",
            "10.0.0.1",
            "vpn-split",
            "netflix.com",
        )];

        let plan = Reconciler::plan(&d, &a);
        assert_eq!(plan.to_add.len(), 1);
        assert_eq!(plan.unchanged, 1);
        assert!(plan.to_remove.is_empty());
    }

    #[test]
    fn test_idempotent() {
        let d = vec![
            desired("10.0.0.0/24", "192.168.1.1", "test", "a"),
            desired("10.0.1.0/24", "192.168.1.1", "test", "b"),
        ];
        let a = vec![
            actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "a"),
            actual("*2", "10.0.1.0/24", "192.168.1.1", "test", "b"),
        ];

        let plan = Reconciler::plan(&d, &a);
        assert!(plan.is_empty());
        assert_eq!(plan.unchanged, 2);
    }

    #[test]
    fn test_into_ops() {
        let d = vec![desired("10.0.2.0/24", "192.168.1.1", "test", "new")];
        let a = vec![actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "stale")];

        let plan = Reconciler::plan(&d, &a);
        let ops = plan.into_ops();

        // Should have 1 remove + 1 add = 2 ops
        assert_eq!(ops.len(), 2);
        assert!(matches!(&ops[0], RouteOp::Remove(id) if id.0 == "*1"));
        assert!(matches!(&ops[1], RouteOp::Add(_)));
    }

    #[test]
    fn test_actual_without_tag_ignored() {
        // Routes without lazydns tags should not be touched
        let d = vec![];
        let a = vec![Route {
            id: Some(ResourceId("*99".to_string())),
            dst_address: "10.0.0.0/8".parse().unwrap(),
            gateway: Gateway::Address("192.168.1.1".parse().unwrap()),
            routing_table: "main".to_string(),
            distance: 1,
            scope: None,
            comment: Some("manual route".to_string()),
            disabled: false,
        }];

        let plan = Reconciler::plan(&d, &a);
        // Should NOT remove untagged routes
        assert!(plan.to_remove.is_empty());
    }

    #[test]
    fn test_update_distance() {
        let d = vec![DesiredRoute {
            dst_address: "10.0.0.0/24".parse().unwrap(),
            gateway: Gateway::Address("192.168.1.1".parse().unwrap()),
            routing_table: "vpn".to_string(),
            distance: 5, // different
            tag: RouteTag::new("test", "a"),
        }];
        let a = vec![actual("*1", "10.0.0.0/24", "192.168.1.1", "test", "a")];

        let plan = Reconciler::plan(&d, &a);
        assert_eq!(plan.to_update.len(), 1);
        let (_, patch) = &plan.to_update[0];
        assert_eq!(patch.distance, Some(5));
        assert!(patch.gateway.is_none()); // unchanged
    }
}
