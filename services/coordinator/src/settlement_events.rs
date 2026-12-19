//! Durable Soroban settlement-event confirmation (Issue #956).

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingSettlement {
    pub tx_hash: String,
    pub table_id: u32,
    pub session_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
struct PersistedState {
    cursor: Option<String>,
    pending: HashMap<String, PendingSettlement>,
    confirmed: HashSet<String>,
}

#[derive(Clone)]
pub struct SettlementEventStore {
    state: Arc<RwLock<PersistedState>>,
    path: PathBuf,
}

impl SettlementEventStore {
    pub async fn open(path: PathBuf) -> Self {
        let state = match tokio::fs::read_to_string(&path).await {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
            Err(_) => PersistedState::default(),
        };
        Self { state: Arc::new(RwLock::new(state)), path }
    }

    pub async fn register_submission(&self, tx_hash: &str, table_id: u32, session_id: &str) {
        if tx_hash.is_empty() || tx_hash == "submitted" { return; }
        let mut state = self.state.write().await;
        state.pending.insert(tx_hash.to_string(), PendingSettlement {
            tx_hash: tx_hash.to_string(), table_id, session_id: session_id.to_string(),
        });
        persist(&self.path, &state).await;
    }

    pub async fn is_confirmed(&self, tx_hash: &str) -> bool {
        self.state.read().await.confirmed.contains(tx_hash)
    }

    pub async fn pending(&self) -> Vec<PendingSettlement> {
        self.state.read().await.pending.values().cloned().collect()
    }

    async fn observe(&self, tx_hash: &str, cursor: String) -> Option<PendingSettlement> {
        let mut state = self.state.write().await;
        let pending = state.pending.remove(tx_hash)?;
        state.confirmed.insert(tx_hash.to_string());
        state.cursor = Some(cursor);
        persist(&self.path, &state).await;
        Some(pending)
    }
}

#[derive(Deserialize)]
struct EventsPage { #[serde(rename = "_embedded")] embedded: Option<Embedded> }
#[derive(Deserialize)]
struct Embedded { records: Vec<EventRecord> }
#[derive(Deserialize)]
struct EventRecord {
    paging_token: String,
    #[serde(default)] transaction_hash: Option<String>,
    #[serde(rename = "type", default)] kind: String,
}

pub fn spawn(
    store: SettlementEventStore,
    horizon_url: String,
    contract_id: String,
    tables: Arc<RwLock<HashMap<u32, crate::TableSession>>>,
) {
    tokio::spawn(async move {
        let interval = Duration::from_secs(
            std::env::var("SETTLEMENT_EVENT_POLL_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(5),
        );
        loop {
            poll_once(&store, &horizon_url, &contract_id, &tables).await;
            tokio::time::sleep(interval).await;
        }
    });
}

async fn poll_once(
    store: &SettlementEventStore,
    horizon_url: &str,
    contract_id: &str,
    tables: &Arc<RwLock<HashMap<u32, crate::TableSession>>>,
) {
    let cursor = store.state.read().await.cursor.clone();
    let mut url = format!("{}/contract_events?contract_id={}&order=asc&limit=200", horizon_url.trim_end_matches('/'), contract_id);
    if let Some(cursor) = cursor { url.push_str(&format!("&cursor={cursor}")); }
    let response = match reqwest::get(url).await { Ok(response) => response, Err(_) => return };
    let page = match response.json::<EventsPage>().await { Ok(page) => page, Err(_) => return };
    let records = match page.embedded { Some(embedded) => embedded.records, None => return };
    for event in records {
        if event.kind != "contract" { continue; }
        let Some(tx_hash) = event.transaction_hash else { continue; };
        if let Some(pending) = store.observe(&tx_hash, event.paging_token).await {
            let mut tables = tables.write().await;
            if let Some(table) = tables.get_mut(&pending.table_id) {
                if table.showdown_tx_hash.as_deref() == Some(tx_hash.as_str()) && table.phase == "settlement_pending" {
                    table.phase = "settlement".to_string();
                    tracing::info!(table_id = pending.table_id, tx_hash = %tx_hash, "settlement event confirmed");
                }
            }
        }
    }
}

async fn persist(path: &PathBuf, state: &PersistedState) {
    if let Some(parent) = path.parent() { let _ = tokio::fs::create_dir_all(parent).await; }
    if let Ok(raw) = serde_json::to_vec_pretty(state) { let _ = tokio::fs::write(path, raw).await; }
}
