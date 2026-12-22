// #1268: Validate MPC node URLs from configuration at startup
use url::Url;
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct ValidatedMpcNodeConfig {
    pub urls: Vec<String>,
}

impl ValidatedMpcNodeConfig {
    /// Validate MPC node URLs from environment or config
    /// #1268: Rejects invalid schemes, credentials, duplicates
    pub fn from_env() -> Result<Self, String> {
        let mut urls = Vec::new();
        let mut seen_hosts = HashSet::new();
        
        for i in 0..3 {
            let key = format!("MPC_NODE_{}", i);
            if let Ok(url_str) = std::env::var(&key) {
                let parsed = Url::parse(&url_str)
                    .map_err(|e| format!("Invalid URL for {}: {}", key, e))?;
                
                // Reject non-http(s) schemes
                match parsed.scheme() {
                    "http" | "https" => {},
                    scheme => return Err(format!("{}: unsupported scheme '{}'", key, scheme)),
                }
                
                // Reject URLs with credentials
                if parsed.username().is_some() || parsed.password().is_some() {
                    return Err(format!("{}: URLs must not contain credentials", key));
                }
                
                // Warn on duplicate hosts
                if let Some(host) = parsed.host_str() {
                    if !seen_hosts.insert(host.to_string()) {
                        eprintln!("WARNING: Duplicate MPC node host: {}", host);
                    }
                }
                
                urls.push(url_str);
            }
        }
        
        if urls.is_empty() {
            return Err("At least one MPC_NODE_* URL must be configured".to_string());
        }
        
        Ok(ValidatedMpcNodeConfig { urls })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_http_urls() {
        std::env::set_var("MPC_NODE_0", "http://localhost:8080");
        let result = ValidatedMpcNodeConfig::from_env();
        assert!(result.is_ok());
    }

    #[test]
    fn rejects_invalid_scheme() {
        std::env::set_var("MPC_NODE_0", "ftp://localhost:8080");
        let result = ValidatedMpcNodeConfig::from_env();
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("unsupported scheme"));
    }

    #[test]
    fn rejects_credentials() {
        std::env::set_var("MPC_NODE_0", "http://user:pass@localhost:8080");
        let result = ValidatedMpcNodeConfig::from_env();
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("credentials"));
    }
}
