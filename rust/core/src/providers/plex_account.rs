use super::Credentials;
use crate::providers::{Failure, append, decode, server_url, status_error};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Client, RequestBuilder, StatusCode};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pin {
    pub id: u64,
    pub code: String,
    #[serde(default)]
    pub expires_in: u64,
    auth_token: Option<String>,
}

#[derive(Deserialize)]
struct User {
    username: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resource {
    name: String,
    client_identifier: String,
    provides: String,
    access_token: Option<String>,
    #[serde(default)]
    connections: Vec<Connection>,
}

#[derive(Deserialize)]
struct Connection {
    uri: String,
    #[serde(default)]
    local: bool,
    #[serde(default)]
    relay: bool,
}

#[derive(Clone, Serialize)]
pub struct ServerChoice {
    pub id: String,
    pub name: String,
}

pub struct Server {
    pub choice: ServerChoice,
    pub candidates: Vec<Credentials>,
}

// Plex's official Ed25519 device JWT flow. Device key material is stored
// only with the provider credential, never in settings snapshots or logs.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct DeviceKey {
    client_id: String,
    private_key: Vec<u8>,
    kid: String,
}

impl DeviceKey {
    fn generate(client_id: String) -> Result<Self, Failure> {
        let document = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .map_err(|_| Failure::Input("Could not create a Plex device key."))?;
        let key = Ed25519KeyPair::from_pkcs8(document.as_ref())
            .map_err(|_| Failure::Input("Could not create a Plex device key."))?;
        let x = URL_SAFE_NO_PAD.encode(key.public_key().as_ref());
        // RFC 7638 thumbprint: canonical public-key members, no private data.
        let canonical = format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#);
        let kid = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()));
        Ok(Self {
            client_id,
            private_key: document.as_ref().to_vec(),
            kid,
        })
    }

    fn key(&self) -> Result<Ed25519KeyPair, Failure> {
        Ed25519KeyPair::from_pkcs8(&self.private_key)
            .map_err(|_| Failure::Input("The saved Plex device key is invalid. Sign in again."))
    }

    fn jwk(&self) -> Result<Value, Failure> {
        let key = self.key()?;
        Ok(
            json!({"kty":"OKP","crv":"Ed25519","x":URL_SAFE_NO_PAD.encode(key.public_key().as_ref()),"kid":self.kid,"use":"sig","alg":"EdDSA"}),
        )
    }

    fn jwt(&self, nonce: Option<&str>, now: i64) -> Result<String, Failure> {
        let header = json!({"kid": self.kid,"alg":"EdDSA","typ":"JWT"});
        let mut claims = json!({"aud":"plex.tv","iss":self.client_id,"scope":"username","iat":now,"exp":now+300});
        if let Some(nonce) = nonce {
            claims["nonce"] = json!(nonce);
        }
        let encode = |value: &Value| {
            serde_json::to_vec(value)
                .map(|bytes| URL_SAFE_NO_PAD.encode(bytes))
                .map_err(|_| Failure::Response("Plex sign-in"))
        };
        let message = format!("{}.{}", encode(&header)?, encode(&claims)?);
        let signature = self.key()?.sign(message.as_bytes());
        Ok(format!(
            "{message}.{}",
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        ))
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct ServerAuth {
    device: DeviceKey,
    resource_id: String,
    pub(super) refresh_at: i64,
}

impl ServerAuth {
    pub(super) fn client_id(&self) -> &str {
        &self.device.client_id
    }
}

#[derive(Deserialize)]
struct Nonce {
    nonce: String,
}

#[derive(Deserialize)]
struct TokenReply {
    #[serde(alias = "authToken")]
    auth_token: String,
}

pub struct Account {
    http: Client,
    endpoint: Url,
    client_id: String,
    device: Option<DeviceKey>,
}

impl Account {
    pub fn new_legacy(http: Client, client_id: String) -> Self {
        Self {
            http,
            endpoint: Url::parse("https://plex.tv/").unwrap(),
            client_id,
            device: None,
        }
    }

    pub fn new_jwt(http: Client, client_id: String) -> Result<Self, Failure> {
        let device = DeviceKey::generate(client_id.clone())?;
        Ok(Self::with_device(http, device))
    }

    fn with_device(http: Client, device: DeviceKey) -> Self {
        Self {
            http,
            endpoint: Url::parse("https://clients.plex.tv/").unwrap(),
            client_id: device.client_id.clone(),
            device: Some(device),
        }
    }

    fn headers(&self, request: RequestBuilder) -> RequestBuilder {
        request
            .header("Accept", "application/json")
            .header("X-Plex-Product", "ReelSignal")
            .header("X-Plex-Version", env!("CARGO_PKG_VERSION"))
            .header("X-Plex-Client-Identifier", &self.client_id)
    }

    pub async fn create_pin(&self) -> Result<Pin, Failure> {
        let request = self
            .http
            .post(append(&self.endpoint, &["api", "v2", "pins"]));
        let request = self.headers(request);
        let request = if let Some(device) = &self.device {
            request.json(&json!({"strong":true,"jwk":device.jwk()?}))
        } else {
            request.query(&[("strong", "true")])
        };
        let pin: Pin = self.get(request).await?;
        if pin.id == 0
            || pin.code.is_empty()
            || pin.code.len() > 128
            || !pin.code.bytes().all(|byte| byte.is_ascii_alphanumeric())
        {
            return Err(Failure::Response("Plex sign-in"));
        }
        Ok(pin)
    }

    pub fn browser_url(&self, pin: &Pin) -> Url {
        let mut params = url::form_urlencoded::Serializer::new(String::new());
        params
            .append_pair("clientID", &self.client_id)
            .append_pair("code", &pin.code)
            .append_pair("context[device][product]", "ReelSignal");
        let mut url = Url::parse("https://app.plex.tv/auth").unwrap();
        url.set_fragment(Some(&format!("?{}", params.finish())));
        url
    }

    pub async fn servers(&self, pin: &Pin) -> Result<Option<Vec<Server>>, Failure> {
        let request = self.http.get(append(
            &self.endpoint,
            &["api", "v2", "pins", &pin.id.to_string()],
        ));
        let request = self.headers(request);
        let request = if let Some(device) = &self.device {
            request.query(&[("deviceJWT", device.jwt(None, crate::now())?)])
        } else {
            request
        };
        let reply: Pin = self.get(request).await?;
        if reply.id != pin.id || reply.code != pin.code {
            return Err(Failure::Response("Plex sign-in"));
        }
        let Some(token) = reply.auth_token.filter(|token| !token.trim().is_empty()) else {
            return Ok(None);
        };
        Ok(Some(self.server_resources(&token).await?))
    }

    async fn server_resources(&self, token: &str) -> Result<Vec<Server>, Failure> {
        let user = self
            .http
            .get(append(&self.endpoint, &["api", "v2", "user"]));
        let resources = self
            .http
            .get(append(&self.endpoint, &["api", "v2", "resources"]))
            .query(&[("includeHttps", "1"), ("includeRelay", "0")]);
        let (user, resources): (User, Vec<Resource>) = tokio::try_join!(
            self.get(self.headers(user).header("X-Plex-Token", token)),
            self.get(self.headers(resources).header("X-Plex-Token", token))
        )?;
        // JWT credentials already carry the client ID with their device key.
        let legacy_id = if self.device.is_none() {
            self.client_id.as_str()
        } else {
            ""
        };
        let mut servers = server_choices(resources, &user.username, legacy_id);
        if let Some(device) = &self.device {
            for server in &mut servers {
                for candidate in &mut server.candidates {
                    candidate.jwt = Some(ServerAuth {
                        device: device.clone(),
                        resource_id: server.choice.id.clone(),
                        refresh_at: crate::now() + 6 * 24 * 60 * 60,
                    });
                }
            }
        }
        Ok(servers)
    }

    async fn refresh_token(&self) -> Result<String, Failure> {
        let device = self
            .device
            .as_ref()
            .ok_or(Failure::Input("Sign in to Plex again."))?;
        let nonce: Nonce = self
            .get(
                self.headers(
                    self.http
                        .get(append(&self.endpoint, &["api", "v2", "auth", "nonce"])),
                ),
            )
            .await?;
        if nonce.nonce.is_empty() || nonce.nonce.len() > 256 {
            return Err(Failure::Response("Plex token refresh"));
        }
        let reply: TokenReply = self
            .get(
                self.headers(
                    self.http
                        .post(append(&self.endpoint, &["api", "v2", "auth", "token"])),
                )
                .json(&json!({"jwt":device.jwt(Some(&nonce.nonce), crate::now())?})),
            )
            .await?;
        if reply.auth_token.trim().is_empty() {
            return Err(Failure::Response("Plex token refresh"));
        }
        Ok(reply.auth_token)
    }

    pub(super) async fn refresh_server(
        http: Client,
        auth: &ServerAuth,
        server: &Url,
        prefer_other: bool,
    ) -> Result<Vec<Credentials>, Failure> {
        let account = Self::with_device(http, auth.device.clone());
        account
            .refresh_server_from_endpoint(&auth.resource_id, server, prefer_other)
            .await
    }

    async fn refresh_server_from_endpoint(
        &self,
        resource: &str,
        server: &Url,
        prefer_other: bool,
    ) -> Result<Vec<Credentials>, Failure> {
        let token = self.refresh_token().await?;
        let servers = self.server_resources(&token).await?;
        let selected = servers
            .into_iter()
            .find(|candidate| candidate.choice.id == resource)
            .ok_or(Failure::Input(
                "The selected Plex server is no longer available. Sign in again.",
            ))?;
        // Only direct HTTPS addresses returned for the saved resource ID
        // may receive its new token. For a network failure, try alternatives first.
        let mut candidates = selected.candidates;
        candidates.sort_by_key(|candidate| (&candidate.server == server) == prefer_other);
        if candidates.is_empty() {
            return Err(Failure::Input(
                "No direct secure connection to the selected Plex server.",
            ));
        }
        Ok(candidates)
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, Failure> {
        let result = request
            .send()
            .await
            .map_err(|_| Failure::Network("Plex sign-in"))?;
        match result.status() {
            StatusCode::OK | StatusCode::CREATED => decode(result, "Plex sign-in").await,
            _ => Err(status_error(&result, "Plex sign-in")),
        }
    }
}

fn server_choices(resources: Vec<Resource>, user: &str, legacy_id: &str) -> Vec<Server> {
    let mut servers = Vec::new();
    for resource in resources {
        if !resource
            .provides
            .split(',')
            .any(|kind| kind.trim() == "server")
            || resource.name.is_empty()
            || resource.client_identifier.is_empty()
            || servers
                .iter()
                .any(|server: &Server| server.choice.id == resource.client_identifier)
        {
            continue;
        }
        let Some(token) = resource.access_token else {
            continue;
        };
        let mut direct: Vec<_> = resource
            .connections
            .into_iter()
            .filter_map(|connection| {
                let uri = server_url(&connection.uri)?;
                // Automatically discovered access tokens are only sent to direct TLS endpoints.
                (!connection.relay && uri.scheme() == "https").then_some((!connection.local, uri))
            })
            .collect();
        direct.sort();
        let mut candidates = Vec::new();
        for (_, uri) in direct {
            if candidates
                .iter()
                .any(|credential: &Credentials| credential.server == uri)
            {
                continue;
            }
            if let Ok(credentials) =
                Credentials::with_client_id(uri.as_str(), &token, user, legacy_id.to_owned())
            {
                candidates.push(credentials);
            }
        }
        if !candidates.is_empty() {
            servers.push(Server {
                choice: ServerChoice {
                    id: resource.client_identifier,
                    name: resource.name,
                },
                candidates,
            });
        }
    }
    servers.sort_by(|a, b| (&a.choice.name, &a.choice.id).cmp(&(&b.choice.name, &b.choice.id)));
    servers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{fixture::serve, http_client, plex::Plex};

    #[tokio::test]
    async fn authorizes_a_pin_and_keeps_tokens_out_of_the_server_picker() {
        let (base, worker) = serve(&[
            (
                "201 Created",
                r#"{"id":8,"code":"fixturecode","expiresIn":120}"#,
            ),
            (
                "200 OK",
                r#"{"id":8,"code":"fixturecode","authToken":"fixture-account"}"#,
            ),
            ("200 OK", r#"{"username":"fixture-user"}"#),
            (
                "200 OK",
                r#"[
                {"name":"Uno","clientIdentifier":"fixture","provides":"server","accessToken":"fixture-server",
                 "connections":[{"uri":"https://secure.test:32400","local":true},
                                {"uri":"http://insecure.test:32400","local":true},
                                {"uri":"https://relay.test","relay":true}]}
            ]"#,
            ),
        ]);
        let mut account = Account::new_legacy(http_client(), "fixture-client".into());
        account.endpoint = base;
        let pin = account.create_pin().await.unwrap();
        let url = account.browser_url(&pin);
        assert_eq!(url.host_str(), Some("app.plex.tv"));
        assert!(url.fragment().unwrap().contains("code=fixturecode"));
        let servers = account.servers(&pin).await.unwrap().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].candidates.len(), 1);
        let (endpoint, media) = serve(&[("200 OK", r#"{"MediaContainer":{}}"#)]);
        let mut saved = servers[0].candidates[0].clone();
        saved.server = endpoint;
        Plex::new(http_client(), saved)
            .verify_connection()
            .await
            .unwrap();
        assert!(media.join().unwrap()[0].contains("x-plex-client-identifier: fixture-client"));
        assert_eq!(
            servers[0].candidates[0].server.host_str(),
            Some("secure.test")
        );
        assert_eq!(
            serde_json::to_value(&servers[0].choice).unwrap(),
            serde_json::json!({"id":"fixture","name":"Uno"})
        );
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("POST /proxy/api/v2/pins?strong=true"));
        assert!(requests[1].starts_with("GET /proxy/api/v2/pins/8"));
        assert!(
            requests[2..]
                .iter()
                .all(|request| request.contains("x-plex-token: fixture-account"))
        );
    }
    #[test]
    fn signed_device_jwt_contains_only_required_claims_and_verifies() {
        let device = DeviceKey::generate("fixture-device".into()).unwrap();
        let jwk = device.jwk().unwrap();
        let jwt = device.jwt(Some("fixture-nonce"), 1_000).unwrap();
        let parts: Vec<_> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
        let payload: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(header["alg"], "EdDSA");
        assert_eq!(header["kid"], jwk["kid"]);
        assert_eq!(payload["aud"], "plex.tv");
        assert_eq!(payload["iss"], "fixture-device");
        assert_eq!(payload["nonce"], "fixture-nonce");
        assert_eq!(payload["scope"], "username");
        assert_eq!(payload["exp"], 1_300);
        assert!(jwk.get("d").is_none());
        let key = URL_SAFE_NO_PAD.decode(jwk["x"].as_str().unwrap()).unwrap();
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
            .verify(
                format!("{}.{}", parts[0], parts[1]).as_bytes(),
                &URL_SAFE_NO_PAD.decode(parts[2]).unwrap(),
            )
            .unwrap();
    }

    #[tokio::test]
    async fn jwt_pin_and_refresh_return_credentials_for_the_exact_selected_server() {
        let resources = r#"[
            {"name":"Other","clientIdentifier":"other","provides":"server","accessToken":"other-token","connections":[{"uri":"https://other.test:32400","local":true}]},
            {"name":"Selected","clientIdentifier":"selected","provides":"server","accessToken":"selected-token","connections":[{"uri":"https://selected.test:32400","local":true},{"uri":"https://updated.test:32400","local":true},{"uri":"http://insecure.test:32400","local":true}]}
        ]"#;
        let (base, worker) = serve(&[
            (
                "201 Created",
                r#"{"id":8,"code":"fixturecode","expiresIn":120}"#,
            ),
            (
                "200 OK",
                r#"{"id":8,"code":"fixturecode","authToken":"fixture-account"}"#,
            ),
            ("200 OK", r#"{"username":"viewer"}"#),
            ("200 OK", resources),
            ("200 OK", r#"{"nonce":"fixture-nonce"}"#),
            ("200 OK", r#"{"auth_token":"fixture-renewed"}"#),
            ("200 OK", r#"{"username":"viewer"}"#),
            ("200 OK", resources),
        ]);
        let mut account = Account::new_jwt(http_client(), "fixture-device".into()).unwrap();
        account.endpoint = base;
        let pin = account.create_pin().await.unwrap();
        let servers = account.servers(&pin).await.unwrap().unwrap();
        let selected = servers
            .iter()
            .find(|server| server.choice.id == "selected")
            .unwrap();
        assert_eq!(selected.candidates.len(), 2);
        let auth = selected.candidates[0].jwt.as_ref().unwrap();
        assert_eq!(auth.resource_id, "selected");
        let credential = account
            .refresh_server_from_endpoint("selected", &selected.candidates[0].server, true)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(credential.token, "selected-token");
        assert_eq!(credential.server.host_str(), Some("updated.test"));
        assert_eq!(credential.jwt.as_ref().unwrap().device.kid, auth.device.kid);
        // Older credentials already have the original identifier inside the device key.
        let saved = serde_json::to_value(&credential).unwrap();
        assert!(saved.get("client_id").is_none());
        let (endpoint, media) = serve(&[("200 OK", r#"{"MediaContainer":{}}"#); 2]);
        for mut candidate in [
            selected.candidates[0].clone(),
            serde_json::from_value(saved).unwrap(),
        ] {
            candidate.server = endpoint.clone();
            Plex::new(http_client(), candidate)
                .verify_connection()
                .await
                .unwrap();
        }
        assert!(
            media
                .join()
                .unwrap()
                .iter()
                .all(|request| { request.contains("x-plex-client-identifier: fixture-device") })
        );
        let requests = worker.join().unwrap();
        assert!(requests[0].starts_with("POST /proxy/api/v2/pins HTTP"));
        assert!(requests[1].starts_with("GET /proxy/api/v2/pins/8?deviceJWT="));
        assert!(requests[4].starts_with("GET /proxy/api/v2/auth/nonce HTTP"));
        assert!(requests[5].starts_with("POST /proxy/api/v2/auth/token HTTP"));
        assert!(requests[6].contains("x-plex-token: fixture-renewed"));
        assert!(requests[7].contains("x-plex-token: fixture-renewed"));
    }
}
