use std::time::Duration;

use reqwest::header::{HeaderMap, AUTHORIZATION};
use reqwest::StatusCode;
use tracing::warn;

use super::error::RosError;
use super::filter::RouteFilter;
use super::serde_helpers::{
    RosAddResponse, RosErrorResponse, RosRouteJson, RosRouteRequest, RosRouteUpdateRequest,
    RosTableJson, RosTableRequest,
};
use super::types::{
    BatchResult, ResourceId, Route, RouteOp, RouteUpdate, RoutingTable,
};

/// Configuration for the RouterOS REST API client.
#[derive(Debug, Clone)]
pub struct RosConfig {
    pub address: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub use_tls: bool,
    pub accept_invalid_certs: bool,
    pub timeout: Duration,
    pub pool_size: usize,
    pub concurrency: usize,
    pub retries: u32,
    pub retry_backoff: Duration,
    pub protected_tables: Vec<String>,
}

impl Default for RosConfig {
    fn default() -> Self {
        Self {
            address: "192.168.88.1".to_string(),
            port: 443,
            username: "admin".to_string(),
            password: String::new(),
            use_tls: true,
            accept_invalid_certs: true,
            timeout: Duration::from_secs(10),
            pool_size: 4,
            concurrency: 8,
            retries: 2,
            retry_backoff: Duration::from_millis(100),
            protected_tables: vec!["main".to_string()],
        }
    }
}

/// RouterOS REST API client with connection pooling.
pub struct RosClient {
    http: reqwest::Client,
    base_url: String,
    config: RosConfig,
}

impl std::fmt::Debug for RosClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RosClient")
            .field("base_url", &self.base_url)
            .field("concurrency", &self.config.concurrency)
            .finish()
    }
}

impl RosClient {
    /// Create a new RouterOS REST API client.
    pub fn new(config: RosConfig) -> Result<Self, RosError> {
        let scheme = if config.use_tls { "https" } else { "http" };
        let base_url = format!("{}://{}:{}", scheme, config.address, config.port);

        let mut auth_value =
            reqwest::header::HeaderValue::from_str(&format!(
                "Basic {}",
                base64_encode(&config.username, &config.password)
            ))
            .map_err(|e| RosError::Connection(format!("invalid auth header: {}", e)))?;
        auth_value.set_sensitive(true);

        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, auth_value);

        let http = reqwest::Client::builder()
            .danger_accept_invalid_certs(config.accept_invalid_certs)
            .timeout(config.timeout)
            .pool_max_idle_per_host(config.pool_size)
            .default_headers(headers)
            .build()?;

        Ok(Self {
            http,
            base_url,
            config,
        })
    }

    /// Returns Err(ProtectedTable) if the table is protected.
    fn check_table_protection(&self, table: &str) -> Result<(), RosError> {
        if self.config.protected_tables.iter().any(|t| t == table) {
            warn!(table = %table, "rejected mutation to protected routing table");
            return Err(RosError::ProtectedTable(table.to_string()));
        }
        Ok(())
    }

    /// Execute a closure with retry on transient errors.
    async fn with_retry<F, Fut, T>(&self, mut f: F) -> Result<T, RosError>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<T, RosError>>,
    {
        let mut last_err = None;
        for attempt in 0..=self.config.retries {
            if attempt > 0 {
                let delay = self.config.retry_backoff * 2u32.pow(attempt - 1);
                tokio::time::sleep(delay).await;
            }
            match f().await {
                Ok(v) => return Ok(v),
                Err(e) if e.is_transient() => {
                    warn!(attempt = attempt + 1, error = %e, "transient error, retrying");
                    last_err = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        Err(last_err.unwrap())
    }

    /// Parse an error response from RouterOS.
    async fn parse_error_response(
        &self,
        status: StatusCode,
        response: reqwest::Response,
    ) -> RosError {
        match status {
            StatusCode::UNAUTHORIZED => RosError::Unauthorized,
            _ => {
                if let Ok(body) = response.json::<RosErrorResponse>().await {
                    let message = body.message.unwrap_or_else(|| status.to_string());
                    // Check for "already have" pattern (duplicate route)
                    if message.contains("already have") {
                        return RosError::AlreadyExists(message);
                    }
                    RosError::Api {
                        code: status.as_u16(),
                        message,
                        detail: body.detail,
                    }
                } else {
                    RosError::Api {
                        code: status.as_u16(),
                        message: status.to_string(),
                        detail: None,
                    }
                }
            }
        }
    }

    // ── Route operations ────────────────────────────────────────────

    /// List routes, applying the filter client-side.
    pub async fn list_routes(&self, filter: &RouteFilter) -> Result<Vec<Route>, RosError> {
        let url = format!("{}/rest/ip/route", self.base_url);

        let routes = self
            .with_retry(|| async {
                let resp = self.http.get(&url).send().await?;
                let status = resp.status();
                if !status.is_success() {
                    return Err(self.parse_error_response(status, resp).await);
                }
                let items: Vec<RosRouteJson> = resp
                    .json()
                    .await
                    .map_err(|e| RosError::InvalidResponse(e.to_string()))?;
                Ok(items)
            })
            .await?;

        let mut result = Vec::new();
        for item in routes {
            // Skip dynamic routes if static_only
            if filter.static_only && item.is_dynamic() {
                continue;
            }
            match item.into_route() {
                Ok(route) => {
                    if filter.matches(&route) {
                        result.push(route);
                    }
                }
                Err(e) => {
                    warn!(error = %e, "skipping unparseable route");
                }
            }
        }
        Ok(result)
    }

    /// Get a single route by ResourceId.
    pub async fn get_route(&self, id: &ResourceId) -> Result<Route, RosError> {
        let url = format!("{}/rest/ip/route/{}", self.base_url, id.0);

        self.with_retry(|| async {
            let resp = self.http.get(&url).send().await?;
            let status = resp.status();
            if status == StatusCode::NOT_FOUND {
                return Err(RosError::NotFound(id.0.clone()));
            }
            if !status.is_success() {
                return Err(self.parse_error_response(status, resp).await);
            }
            let item: RosRouteJson = resp
                .json()
                .await
                .map_err(|e| RosError::InvalidResponse(e.to_string()))?;
            item.into_route()
                .map_err(|e| RosError::InvalidResponse(e))
        })
        .await
    }

    /// Add a new static route. Returns the assigned ResourceId.
    pub async fn add_route(&self, route: &Route) -> Result<ResourceId, RosError> {
        self.check_table_protection(&route.routing_table)?;

        let url = format!("{}/rest/ip/route", self.base_url);
        let body = RosRouteRequest::from(route);

        self.with_retry(|| {
            let url = url.clone();
            let body_json = serde_json::to_value(&body)
                .map_err(|e| RosError::InvalidResponse(e.to_string()));
            async move {
                let body_json = body_json?;
                let resp = self.http.put(&url).json(&body_json).send().await?;
                let status = resp.status();
                if !status.is_success() {
                    return Err(self.parse_error_response(status, resp).await);
                }
                let add_resp: RosAddResponse = resp
                    .json()
                    .await
                    .map_err(|e| RosError::InvalidResponse(e.to_string()))?;
                let id = add_resp.id().ok_or_else(|| {
                    RosError::InvalidResponse("no .id or ret in add response".to_string())
                })?;
                Ok(ResourceId(id.to_string()))
            }
        })
        .await
    }

    /// Update an existing route (partial update).
    pub async fn update_route(
        &self,
        id: &ResourceId,
        patch: &RouteUpdate,
    ) -> Result<(), RosError> {
        // Check if moving to a protected table
        if let Some(ref table) = patch.routing_table {
            self.check_table_protection(table)?;
        }

        // Check if the existing route is in a protected table
        let existing = self.get_route(id).await?;
        self.check_table_protection(&existing.routing_table)?;

        let url = format!("{}/rest/ip/route/{}", self.base_url, id.0);
        let body = RosRouteUpdateRequest::from(patch);

        self.with_retry(|| {
            let url = url.clone();
            let body_json = serde_json::to_value(&body)
                .map_err(|e| RosError::InvalidResponse(e.to_string()));
            async move {
                let body_json = body_json?;
                let resp = self.http.patch(&url).json(&body_json).send().await?;
                let status = resp.status();
                if !status.is_success() {
                    return Err(self.parse_error_response(status, resp).await);
                }
                Ok(())
            }
        })
        .await
    }

    /// Remove a route by ResourceId.
    pub async fn remove_route(&self, id: &ResourceId) -> Result<(), RosError> {
        // Fetch route to check its table
        let existing = self.get_route(id).await?;
        self.check_table_protection(&existing.routing_table)?;

        let url = format!("{}/rest/ip/route/{}", self.base_url, id.0);

        self.with_retry(|| async {
            let resp = self.http.delete(&url).send().await?;
            let status = resp.status();
            if status == StatusCode::NOT_FOUND {
                return Err(RosError::NotFound(id.0.clone()));
            }
            if !status.is_success() {
                return Err(self.parse_error_response(status, resp).await);
            }
            Ok(())
        })
        .await
    }

    /// Apply a batch of operations.
    ///
    /// Fails the entire batch if any operation targets a protected table.
    /// Order: removes → updates → adds.
    pub async fn apply_batch(&self, ops: Vec<RouteOp>) -> BatchResult {
        if ops.is_empty() {
            return BatchResult::empty();
        }

        // Pre-validate: check all ops for table protection before executing any
        for op in &ops {
            if let Err(e) = self.check_batch_op_table(op).await {
                return BatchResult {
                    succeeded: 0,
                    failed: vec![(op.clone(), e)],
                    total_retries: 0,
                };
            }
        }

        let mut removes = Vec::new();
        let mut updates = Vec::new();
        let mut adds = Vec::new();

        for op in ops {
            match op {
                RouteOp::Remove(_) => removes.push(op),
                RouteOp::Update(_, _) => updates.push(op),
                RouteOp::Add(_) => adds.push(op),
            }
        }

        let mut succeeded = 0;
        let mut failed = Vec::new();
        let total_retries = 0;

        // Execute removes first
        for op in removes {
            if let RouteOp::Remove(ref id) = op {
                match self.remove_route_unchecked(id).await {
                    Ok(()) => succeeded += 1,
                    Err(e) => failed.push((op, e)),
                }
            }
        }

        // Then updates
        for op in updates {
            if let RouteOp::Update(ref id, ref patch) = op {
                match self.update_route_unchecked(id, patch).await {
                    Ok(()) => succeeded += 1,
                    Err(e) => failed.push((op, e)),
                }
            }
        }

        // Then adds
        for op in adds {
            if let RouteOp::Add(ref route) = op {
                match self.add_route_unchecked(route).await {
                    Ok(_) => succeeded += 1,
                    Err(e) => failed.push((op, e)),
                }
            }
        }

        BatchResult {
            succeeded,
            failed,
            total_retries,
        }
    }

    /// Check if a batch op targets a protected table.
    async fn check_batch_op_table(&self, op: &RouteOp) -> Result<(), RosError> {
        match op {
            RouteOp::Add(route) => self.check_table_protection(&route.routing_table),
            RouteOp::Update(id, patch) => {
                if let Some(ref table) = patch.routing_table {
                    self.check_table_protection(table)?;
                }
                let existing = self.get_route(id).await?;
                self.check_table_protection(&existing.routing_table)
            }
            RouteOp::Remove(id) => {
                let existing = self.get_route(id).await?;
                self.check_table_protection(&existing.routing_table)
            }
        }
    }

    /// Remove without table protection check (already validated in batch).
    async fn remove_route_unchecked(&self, id: &ResourceId) -> Result<(), RosError> {
        let url = format!("{}/rest/ip/route/{}", self.base_url, id.0);
        self.with_retry(|| async {
            let resp = self.http.delete(&url).send().await?;
            let status = resp.status();
            if status == StatusCode::NOT_FOUND {
                return Err(RosError::NotFound(id.0.clone()));
            }
            if !status.is_success() {
                return Err(self.parse_error_response(status, resp).await);
            }
            Ok(())
        })
        .await
    }

    /// Update without table protection check (already validated in batch).
    async fn update_route_unchecked(
        &self,
        id: &ResourceId,
        patch: &RouteUpdate,
    ) -> Result<(), RosError> {
        let url = format!("{}/rest/ip/route/{}", self.base_url, id.0);
        let body = RosRouteUpdateRequest::from(patch);
        self.with_retry(|| {
            let url = url.clone();
            let body_json = serde_json::to_value(&body)
                .map_err(|e| RosError::InvalidResponse(e.to_string()));
            async move {
                let body_json = body_json?;
                let resp = self.http.patch(&url).json(&body_json).send().await?;
                let status = resp.status();
                if !status.is_success() {
                    return Err(self.parse_error_response(status, resp).await);
                }
                Ok(())
            }
        })
        .await
    }

    /// Add without table protection check (already validated in batch).
    async fn add_route_unchecked(&self, route: &Route) -> Result<ResourceId, RosError> {
        let url = format!("{}/rest/ip/route", self.base_url);
        let body = RosRouteRequest::from(route);
        self.with_retry(|| {
            let url = url.clone();
            let body_json = serde_json::to_value(&body)
                .map_err(|e| RosError::InvalidResponse(e.to_string()));
            async move {
                let body_json = body_json?;
                let resp = self.http.put(&url).json(&body_json).send().await?;
                let status = resp.status();
                if !status.is_success() {
                    return Err(self.parse_error_response(status, resp).await);
                }
                let add_resp: RosAddResponse = resp
                    .json()
                    .await
                    .map_err(|e| RosError::InvalidResponse(e.to_string()))?;
                let id = add_resp.id().ok_or_else(|| {
                    RosError::InvalidResponse("no .id or ret in add response".to_string())
                })?;
                Ok(ResourceId(id.to_string()))
            }
        })
        .await
    }

    // ── Table operations ────────────────────────────────────────────

    /// List all routing tables.
    pub async fn list_tables(&self) -> Result<Vec<RoutingTable>, RosError> {
        let url = format!("{}/rest/routing/table", self.base_url);

        self.with_retry(|| async {
            let resp = self.http.get(&url).send().await?;
            let status = resp.status();
            if !status.is_success() {
                return Err(self.parse_error_response(status, resp).await);
            }
            let items: Vec<RosTableJson> = resp
                .json()
                .await
                .map_err(|e| RosError::InvalidResponse(e.to_string()))?;
            Ok(items.into_iter().map(|t| t.into_table()).collect())
        })
        .await
    }

    /// Add a new routing table.
    pub async fn add_table(&self, table: &RoutingTable) -> Result<(), RosError> {
        let url = format!("{}/rest/routing/table", self.base_url);
        let body = RosTableRequest::from(table);

        self.with_retry(|| {
            let url = url.clone();
            let body_json = serde_json::to_value(&body)
                .map_err(|e| RosError::InvalidResponse(e.to_string()));
            async move {
                let body_json = body_json?;
                let resp = self.http.put(&url).json(&body_json).send().await?;
                let status = resp.status();
                if !status.is_success() {
                    return Err(self.parse_error_response(status, resp).await);
                }
                Ok(())
            }
        })
        .await
    }

    /// Remove a routing table by ResourceId.
    pub async fn remove_table(&self, id: &ResourceId) -> Result<(), RosError> {
        let url = format!("{}/rest/routing/table/{}", self.base_url, id.0);

        self.with_retry(|| async {
            let resp = self.http.delete(&url).send().await?;
            let status = resp.status();
            if !status.is_success() {
                return Err(self.parse_error_response(status, resp).await);
            }
            Ok(())
        })
        .await
    }

    /// Get the base URL for testing/debugging.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Get a reference to the config.
    pub fn config(&self) -> &RosConfig {
        &self.config
    }
}

fn base64_encode(username: &str, password: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", username, password))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ros::types::Gateway;

    #[test]
    fn test_config_defaults() {
        let config = RosConfig::default();
        assert_eq!(config.port, 443);
        assert!(config.use_tls);
        assert!(config.accept_invalid_certs);
        assert_eq!(config.timeout, Duration::from_secs(10));
        assert_eq!(config.concurrency, 8);
        assert_eq!(config.retries, 2);
        assert_eq!(config.protected_tables, vec!["main".to_string()]);
    }

    #[test]
    fn test_client_creation() {
        let config = RosConfig {
            address: "192.168.88.1".to_string(),
            use_tls: false,
            port: 80,
            ..Default::default()
        };
        let client = RosClient::new(config).unwrap();
        assert_eq!(client.base_url(), "http://192.168.88.1:80");
    }

    #[test]
    fn test_client_tls_url() {
        let config = RosConfig::default();
        let client = RosClient::new(config).unwrap();
        assert_eq!(client.base_url(), "https://192.168.88.1:443");
    }

    #[test]
    fn test_table_protection_default() {
        let config = RosConfig::default();
        let client = RosClient::new(config).unwrap();
        assert!(client.check_table_protection("main").is_err());
        assert!(client.check_table_protection("vpn").is_ok());
    }

    #[test]
    fn test_table_protection_custom() {
        let config = RosConfig {
            protected_tables: vec!["main".to_string(), "production".to_string()],
            ..Default::default()
        };
        let client = RosClient::new(config).unwrap();
        assert!(client.check_table_protection("main").is_err());
        assert!(client.check_table_protection("production").is_err());
        assert!(client.check_table_protection("vpn").is_ok());
    }

    #[test]
    fn test_table_protection_disabled() {
        let config = RosConfig {
            protected_tables: vec![],
            ..Default::default()
        };
        let client = RosClient::new(config).unwrap();
        assert!(client.check_table_protection("main").is_ok());
    }

    #[tokio::test]
    async fn test_add_route_protected_table() {
        let config = RosConfig::default();
        let client = RosClient::new(config).unwrap();

        let route = Route {
            id: None,
            dst_address: "10.0.0.0/8".parse().unwrap(),
            gateway: Gateway::Address("192.168.1.1".parse().unwrap()),
            routing_table: "main".to_string(),
            distance: 1,
            scope: None,
            comment: None,
            disabled: false,
        };

        let err = client.add_route(&route).await.unwrap_err();
        assert!(matches!(err, RosError::ProtectedTable(ref t) if t == "main"));
    }

    #[tokio::test]
    async fn test_batch_rejects_protected_table() {
        let config = RosConfig::default();
        let client = RosClient::new(config).unwrap();

        let route = Route {
            id: None,
            dst_address: "10.0.0.0/8".parse().unwrap(),
            gateway: Gateway::Address("192.168.1.1".parse().unwrap()),
            routing_table: "main".to_string(),
            distance: 1,
            scope: None,
            comment: None,
            disabled: false,
        };

        let result = client.apply_batch(vec![RouteOp::Add(route)]).await;
        assert_eq!(result.succeeded, 0);
        assert_eq!(result.failed.len(), 1);
        assert!(matches!(
            result.failed[0].1,
            RosError::ProtectedTable(ref t) if t == "main"
        ));
    }

    #[test]
    fn test_base64_encode() {
        let encoded = base64_encode("admin", "");
        assert_eq!(encoded, "YWRtaW46");
    }
}
