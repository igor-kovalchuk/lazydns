use std::time::Duration;

/// Errors specific to RouterOS REST API operations.
#[derive(Debug, thiserror::Error)]
pub enum RosError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("RouterOS error {code}: {message}")]
    Api {
        code: u16,
        message: String,
        detail: Option<String>,
    },

    #[error("authentication failed")]
    Unauthorized,

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("route already exists: {0}")]
    AlreadyExists(String),

    #[error("connection failed: {0}")]
    Connection(String),

    #[error("invalid response: {0}")]
    InvalidResponse(String),

    #[error("timeout after {0:?}")]
    Timeout(Duration),

    #[error("operation rejected: routing table \"{0}\" is protected")]
    ProtectedTable(String),
}

impl RosError {
    /// Whether this error is transient and the request should be retried.
    pub fn is_transient(&self) -> bool {
        match self {
            RosError::Http(e) => {
                e.is_timeout()
                    || e.is_connect()
                    || e.status()
                        .is_some_and(|s| s.is_server_error())
            }
            RosError::Timeout(_) | RosError::Connection(_) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_protected_table_error() {
        let err = RosError::ProtectedTable("main".to_string());
        assert!(err.to_string().contains("main"));
        assert!(err.to_string().contains("protected"));
        assert!(!err.is_transient());
    }

    #[test]
    fn test_transient_errors() {
        assert!(RosError::Timeout(Duration::from_secs(1)).is_transient());
        assert!(RosError::Connection("reset".to_string()).is_transient());
        assert!(!RosError::Unauthorized.is_transient());
        assert!(!RosError::NotFound("*1A".to_string()).is_transient());
        assert!(!RosError::AlreadyExists("10.0.0.0/8".to_string()).is_transient());
        assert!(!RosError::ProtectedTable("main".to_string()).is_transient());
    }

    #[test]
    fn test_api_error_display() {
        let err = RosError::Api {
            code: 400,
            message: "bad request".to_string(),
            detail: Some("invalid gateway".to_string()),
        };
        assert!(err.to_string().contains("400"));
        assert!(err.to_string().contains("bad request"));
    }
}
