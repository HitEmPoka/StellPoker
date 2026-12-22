// #1269: HTTP client utilities with explicit timeouts for MPC and RPC calls
use std::time::Duration;
use reqwest::{Client, ClientBuilder};

/// Create an HTTP client with connection and request timeouts
/// #1269: Prevents indefinite hangs on unresponsive peers
pub fn create_http_client() -> Client {
    let timeout = Duration::from_secs(30);
    let connect_timeout = Duration::from_secs(10);
    
    ClientBuilder::new()
        .timeout(timeout)
        .connect_timeout(connect_timeout)
        .build()
        .expect("Failed to build HTTP client")
}

/// Create a client specifically for MPC node calls with stricter timeouts
pub fn create_mpc_client() -> Client {
    let timeout = Duration::from_secs(60);
    let connect_timeout = Duration::from_secs(5);
    
    ClientBuilder::new()
        .timeout(timeout)
        .connect_timeout(connect_timeout)
        .build()
        .expect("Failed to build MPC client")
}

/// Create a client for RPC calls with standard timeouts
pub fn create_rpc_client() -> Client {
    let timeout = Duration::from_secs(30);
    let connect_timeout = Duration::from_secs(10);
    
    ClientBuilder::new()
        .timeout(timeout)
        .connect_timeout(connect_timeout)
        .build()
        .expect("Failed to build RPC client")
}
