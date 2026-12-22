use super::Credentials;
use crate::providers::{Failure, append, decode, server_url, status_error};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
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

pub struct Account {
    http: Client,
    endpoint: Url,
    client_id: String,
}

impl Account {
    pub fn new(http: Client, client_id: String) -> Self {
        Self {
            http,
            endpoint: Url::parse("https://plex.tv/").unwrap(),
            client_id,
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
        let pin: Pin = self
            .get(self.headers(request).query(&[("strong", "true")]))
            .await?;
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
        let reply: Pin = self.get(self.headers(request)).await?;
        if reply.id != pin.id || reply.code != pin.code {
            return Err(Failure::Response("Plex sign-in"));
        }
        let Some(token) = reply.auth_token.filter(|token| !token.trim().is_empty()) else {
            return Ok(None);
        };
        let user = self
            .http
            .get(append(&self.endpoint, &["api", "v2", "user"]));
        let resources = self
            .http
            .get(append(&self.endpoint, &["api", "v2", "resources"]))
            .query(&[("includeHttps", "1"), ("includeRelay", "0")]);
        let (user, resources): (User, Vec<Resource>) = tokio::try_join!(
            self.get(self.headers(user).header("X-Plex-Token", &token)),
            self.get(self.headers(resources).header("X-Plex-Token", &token))
        )?;
        Ok(Some(server_choices(resources, &user.username)))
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

fn server_choices(resources: Vec<Resource>, user: &str) -> Vec<Server> {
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
            if let Ok(credentials) = Credentials::new(uri.as_str(), &token, user) {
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
    use crate::providers::{fixture::serve, http_client};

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
        let mut account = Account::new(http_client(), "fixture-client".into());
        account.endpoint = base;
        let pin = account.create_pin().await.unwrap();
        let url = account.browser_url(&pin);
        assert_eq!(url.host_str(), Some("app.plex.tv"));
        assert!(url.fragment().unwrap().contains("code=fixturecode"));
        let servers = account.servers(&pin).await.unwrap().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].candidates.len(), 1);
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
}
