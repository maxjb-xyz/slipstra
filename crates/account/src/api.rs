//! HTTP calls to the Slipstra API (`apps/api/src/index.ts`).

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{AccountError, Result};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResponse {
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    pub status: String,
    pub new_account: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
    pub os: String,
    pub public_key: String,
    pub status: String,
    pub created_at: u64,
    pub approved_at: Option<u64>,
    #[serde(default)]
    pub wrapped_key: Option<String>,
}

/// The generated app catalog as the API served it, not yet verified.
#[derive(Debug, Clone)]
pub struct AppCatalog {
    pub bytes: Vec<u8>,
    pub signature: String,
    pub etag: Option<String>,
}

/// One HTTP client for the whole process. A client per call would load the root
/// certificates, open a new TLS connection and leave its socket open each time; under load
/// that ran the agent out of file handles (macOS allows a background service 256).
fn shared_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .user_agent(concat!("slipstra-agent/", env!("CARGO_PKG_VERSION")))
                .timeout(std::time::Duration::from_secs(30))
                .pool_idle_timeout(std::time::Duration::from_secs(60))
                .pool_max_idle_per_host(8)
                .build()
                .expect("HTTP client builds")
        })
        .clone()
}

pub struct Api {
    base: String,
    http: reqwest::Client,
}

impl Api {
    pub fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            http: shared_client(),
        }
    }

    async fn send<T: for<'de> Deserialize<'de>>(&self, req: reqwest::RequestBuilder) -> Result<T> {
        let res = req
            .send()
            .await
            .map_err(|e| AccountError::Network(e.to_string()))?;
        let status = res.status();
        let body: serde_json::Value = res.json().await.unwrap_or_default();
        if status.is_success() {
            return serde_json::from_value(body).map_err(|e| AccountError::Server(e.to_string()));
        }
        let message = body
            .get("error")
            .and_then(|e| e.as_str())
            .unwrap_or("unexpected response")
            .to_string();
        Err(match status.as_u16() {
            401 => AccountError::SignedOut(message),
            _ => AccountError::Server(message),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub async fn start(&self, email: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .post(self.url("/v1/auth/email/start"))
                    .json(&json!({ "email": email })),
            )
            .await?;
        Ok(())
    }

    pub async fn verify(
        &self,
        email: &str,
        code: &str,
        name: &str,
        os: &str,
        public_key: &str,
    ) -> Result<VerifyResponse> {
        let body = json!({
            "email": email,
            "code": code,
            "device": { "name": name, "os": os, "publicKey": public_key },
        });
        self.send(
            self.http
                .post(self.url("/v1/auth/email/verify"))
                .json(&body),
        )
        .await
    }

    pub async fn me(&self, token: &str) -> Result<RemoteDevice> {
        self.send(self.http.get(self.url("/v1/devices/me")).bearer_auth(token))
            .await
    }

    pub async fn set_verifier(&self, token: &str, verifier: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .put(self.url("/v1/account/vault-verifier"))
                    .bearer_auth(token)
                    .json(&json!({ "verifier": verifier })),
            )
            .await?;
        Ok(())
    }

    pub async fn recover(&self, token: &str, verifier: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .post(self.url("/v1/devices/me/recover"))
                    .bearer_auth(token)
                    .json(&json!({ "verifier": verifier })),
            )
            .await?;
        Ok(())
    }

    /// Replace this computer's public key with its hybrid one (same X25519 half).
    pub async fn set_public_key(&self, token: &str, public_key: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .put(self.url("/v1/devices/me/public-key"))
                    .bearer_auth(token)
                    .json(&json!({ "publicKey": public_key })),
            )
            .await?;
        Ok(())
    }

    /// Tell the server this computer has its profile key, so it deletes the wrapped copy.
    pub async fn key_received(&self, token: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .post(self.url("/v1/devices/me/key-received"))
                    .bearer_auth(token),
            )
            .await?;
        Ok(())
    }

    pub async fn devices(&self, token: &str) -> Result<Vec<RemoteDevice>> {
        #[derive(Deserialize)]
        struct List {
            devices: Vec<RemoteDevice>,
        }
        let list: List = self
            .send(self.http.get(self.url("/v1/devices")).bearer_auth(token))
            .await?;
        Ok(list.devices)
    }

    pub async fn approve(&self, token: &str, id: &str, wrapped_key: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .post(self.url(&format!("/v1/devices/{id}/approve")))
                    .bearer_auth(token)
                    .json(&json!({ "wrappedKey": wrapped_key })),
            )
            .await?;
        Ok(())
    }

    pub async fn revoke(&self, token: &str, id: &str) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .post(self.url(&format!("/v1/devices/{id}/revoke")))
                    .bearer_auth(token),
            )
            .await?;
        Ok(())
    }

    pub async fn put_blob(&self, token: &str, kind: &str, id: &str, sealed: Vec<u8>) -> Result<()> {
        let _: serde_json::Value = self
            .send(
                self.http
                    .put(self.url(&format!("/v1/blobs/{kind}/{id}")))
                    .bearer_auth(token)
                    .timeout(std::time::Duration::from_secs(120))
                    .header("Content-Type", "application/octet-stream")
                    .body(sealed),
            )
            .await?;
        Ok(())
    }

    /// The generated app catalog and its signature, or `None` when it hasn't changed since
    /// `etag` or the API has none yet. The caller checks the signature.
    pub async fn app_catalog(&self, etag: Option<&str>) -> Result<Option<AppCatalog>> {
        let mut req = self
            .http
            .get(self.url("/v1/catalog/apps"))
            .timeout(std::time::Duration::from_secs(120));
        if let Some(etag) = etag {
            req = req.header("If-None-Match", etag);
        }
        let res = req
            .send()
            .await
            .map_err(|e| AccountError::Network(e.to_string()))?;
        match res.status().as_u16() {
            304 | 404 => return Ok(None),
            s if !(200..300).contains(&s) => {
                return Err(AccountError::Server(format!("catalog: HTTP {s}")))
            }
            _ => {}
        }
        let header = |name: &str| {
            res.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let signature = header("x-slipstra-signature")
            .ok_or_else(|| AccountError::Server("the catalog came without a signature".into()))?;
        let etag = header("etag");
        let bytes = res
            .bytes()
            .await
            .map_err(|e| AccountError::Network(e.to_string()))?
            .to_vec();
        Ok(Some(AppCatalog {
            bytes,
            signature,
            etag,
        }))
    }

    pub async fn get_blob(&self, token: &str, kind: &str, id: &str) -> Result<Vec<u8>> {
        let res = self
            .http
            .get(self.url(&format!("/v1/blobs/{kind}/{id}")))
            .bearer_auth(token)
            .timeout(std::time::Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| AccountError::Network(e.to_string()))?;
        if res.status().is_success() {
            return res
                .bytes()
                .await
                .map(|b| b.to_vec())
                .map_err(|e| AccountError::Network(e.to_string()));
        }
        let status = res.status().as_u16();
        let body: serde_json::Value = res.json().await.unwrap_or_default();
        let message = body
            .get("error")
            .and_then(|e| e.as_str())
            .unwrap_or("unexpected response")
            .to_string();
        Err(match status {
            401 => AccountError::SignedOut(message),
            _ => AccountError::Server(message),
        })
    }
}
