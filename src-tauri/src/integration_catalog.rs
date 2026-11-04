//! Metadata-only discovery from the official MCP Registry. Registry publication
//! is not a trust grant: results only prefill an explicit setup review.
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{collections::HashSet, net::IpAddr, time::Duration};
use tokio::sync::watch;
use url::Url;

const REGISTRY: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";
const MAX_RESPONSE: usize = 1024 * 1024;

pub async fn search(
    query: &str,
    cursor: Option<&str>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Value, String> {
    if query.len() > 512
        || cursor.is_some_and(|value| value.len() > 4096 || value.contains(['\r', '\n', '\0']))
    {
        return Err("The integration search or page cursor is too long".into());
    }
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    if !query.trim().is_empty() && query.trim().chars().count() < 3 {
        return Err("Enter at least 3 characters to search the MCP Registry".into());
    }
    let mut url = Url::parse(REGISTRY).map_err(|_| "Invalid registry endpoint")?;
    url.query_pairs_mut()
        .append_pair("search", query.trim())
        .append_pair("version", "latest")
        .append_pair("limit", "20");
    if let Some(cursor) = cursor.filter(|value| !value.is_empty()) {
        url.query_pairs_mut().append_pair("cursor", cursor);
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("hStudio/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "Cannot prepare the integration catalog connection")?;
    let response = tokio::select! {
        _ = cancel.changed() => return Err("Cancelled".into()),
        response = client.get(url).send() => response.map_err(|_| "The MCP Registry could not be reached. Check your connection and try again.")?,
    };
    if !response.status().is_success() {
        if matches!(response.status().as_u16(), 400 | 422) {
            return Err("The MCP Registry rejected this search. Change the query and try again.".into());
        }
        return Err(format!(
            "The MCP Registry returned HTTP {}. Try again later.",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE as u64)
    {
        return Err("The MCP Registry response exceeds its size limit".into());
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! { _ = cancel.changed() => return Err("Cancelled".into()), chunk = stream.next() => chunk };
        let Some(chunk) = chunk else { break };
        let chunk = chunk.map_err(|_| "The MCP Registry response was interrupted")?;
        if bytes.len() + chunk.len() > MAX_RESPONSE {
            return Err("The MCP Registry response exceeds its size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "The MCP Registry returned invalid metadata")?;
    normalize_page(&value)
}

fn safe_https(value: &str) -> Option<String> {
    let url = Url::parse(value).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || value.contains(['{', '}'])
    {
        return None;
    }
    let host = url.host_str()?;
    if host.eq_ignore_ascii_case("localhost")
        || host.ends_with(".localhost")
        || host.ends_with(".local")
    {
        return None;
    }
    if let Ok(address) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        let private = match address {
            IpAddr::V4(ip) => {
                ip.is_private()
                    || ip.is_loopback()
                    || ip.is_link_local()
                    || ip.is_unspecified()
                    || ip.is_broadcast()
            }
            IpAddr::V6(ip) => {
                ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_unique_local()
                    || ip.is_unicast_link_local()
            }
        };
        if private {
            return None;
        }
    }
    if url.query_pairs().any(|(name, _)| {
        matches!(
            name.to_ascii_lowercase().as_str(),
            "token" | "api_key" | "apikey" | "key" | "secret" | "password" | "access_token"
        )
    }) {
        return None;
    }
    Some(url.to_string())
}
fn npm_identifier(value: &str) -> bool {
    let segment = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['.', '-'])
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    };
    if let Some(scoped) = value.strip_prefix('@') {
        let Some((scope, name)) = scoped.split_once('/') else {
            return false;
        };
        segment(scope) && segment(name)
    } else {
        segment(value)
    }
}
fn descriptors(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["isRequired"] == true)
        .filter_map(|item| item["name"].as_str())
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 128
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
        })
        .take(32)
        .map(str::to_owned)
        .collect()
}
fn normalize_page(value: &Value) -> Result<Value, String> {
    let servers = value["servers"]
        .as_array()
        .ok_or("The MCP Registry response has no server list")?;
    if servers.len() > 100 {
        return Err("The MCP Registry returned too many records".into());
    }
    let mut entries = Vec::new();
    let mut names = HashSet::new();
    for record in servers {
        let status =
            record["_meta"]["io.modelcontextprotocol.registry/official"]["status"].as_str();
        if status.is_some_and(|status| status != "active") {
            continue;
        }
        let server = &record["server"];
        let Some(name) = server["name"]
            .as_str()
            .filter(|name| !name.is_empty() && name.len() <= 256)
        else {
            continue;
        };
        if !names.insert(name.to_owned()) {
            continue;
        }
        let version = server["version"].as_str().unwrap_or("");
        if version.len() > 120 {
            continue;
        }
        let website = server["websiteUrl"]
            .as_str()
            .and_then(safe_https)
            .or_else(|| server["repository"]["url"].as_str().and_then(safe_https))
            .unwrap_or_else(|| "https://registry.modelcontextprotocol.io".into());
        let mut entry = json!({"id":format!("registry:{name}@{version}"),"name":name,"description":server["description"].as_str().unwrap_or("").chars().take(2000).collect::<String>(),"version":version,"website":website,"source":"MCP Registry","supported":false,"installable":false,"setupNotes":"This server's packaging or transport requires manual setup. Review its documentation before connecting."});
        let remote = server["remotes"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|remote| {
                if remote["type"] != "streamable-http" {
                    return None;
                }
                safe_https(remote["url"].as_str()?).map(|url| (remote, url))
            });
        if let Some((remote, url)) = remote {
            let required = descriptors(&remote["headers"]);
            entry["transport"] = json!("http");
            entry["url"] = json!(url);
            entry["supported"] = json!(true);
            entry["requiredHeaders"] = json!(required);
            entry["requiresConfiguration"] = json!(!required.is_empty());
            entry["setupNotes"]=json!("Review the server and endpoint before connecting. The service may require browser sign-in or credentials; registry publication does not verify its safety.");
        } else if let Some(package) =
            server["packages"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|package| {
                    package["registryType"] == "npm"
                        && package["transport"]["type"] == "stdio"
                        && package["identifier"].as_str().is_some_and(npm_identifier)
                        && package["version"]
                            .as_str()
                            .is_some_and(|version| semver::Version::parse(version).is_ok())
                        && package["registryBaseUrl"].as_str().is_none_or(|base| {
                            base == "https://registry.npmjs.org"
                                || base == "https://registry.npmjs.org/"
                        })
                })
        {
            let mut args = vec![
                json!("--yes"),
                json!(format!(
                    "{}@{}",
                    package["identifier"].as_str().unwrap(),
                    package["version"].as_str().unwrap()
                )),
            ];
            let mut incomplete = false;
            for argument in package["packageArguments"]
                .as_array()
                .into_iter()
                .flatten()
                .take(64)
            {
                if let Some(value) = argument["value"].as_str().filter(|value| {
                    value.len() <= 4096 && !value.contains(['{', '}', '\0', '\n', '\r'])
                }) {
                    if argument["type"] == "named" {
                        if let Some(name) = argument["name"].as_str().filter(|name| {
                            name.starts_with('-')
                                && name.len() <= 128
                                && !name.contains(['\0', '\n', '\r', ' '])
                        }) {
                            args.push(json!(name));
                        } else {
                            incomplete = true;
                            continue;
                        }
                    }
                    args.push(json!(value));
                } else {
                    incomplete = true;
                }
            }
            let required = descriptors(&package["environmentVariables"]);
            entry["transport"] = json!("stdio");
            entry["command"] = json!("npx");
            entry["args"] = json!(args);
            entry["supported"] = json!(true);
            entry["requiredEnvironment"] = json!(required);
            entry["requiresManualArguments"] = json!(incomplete);
            entry["requiresConfiguration"] = json!(incomplete || !required.is_empty());
            entry["setupNotes"] = json!(if incomplete {
                "Review this npm package and complete its arguments and environment before connecting. Node.js/npm are required. Connecting runs third-party code with your account's permissions; publication is not a safety review."
            } else {
                "Review this pinned npm package and any required environment before connecting. Node.js/npm are required. Connecting may download and run third-party code with your account's permissions; publication is not a safety review."
            });
        }
        entries.push(entry);
    }
    let cursor = value["metadata"]["nextCursor"]
        .as_str()
        .filter(|cursor| !cursor.is_empty() && cursor.len() <= 4096);
    Ok(json!({"entries":entries,"cursor":cursor}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn short_searches_are_rejected_before_contacting_the_registry() {
        let (_tx, mut cancel) = watch::channel(false);
        for query in ["r", "re", " re ", "é", "你好"] {
            assert_eq!(search(query, None, &mut cancel).await.unwrap_err(),
                "Enter at least 3 characters to search the MCP Registry");
        }
    }
    #[test]
    fn remote_records_are_metadata_only_without_credentials_or_unsupported_transports() {
        let page=normalize_page(&json!({"servers":[{"server":{"name":"example/remote","version":"1","description":"Remote tool","remotes":[{"type":"streamable-http","url":"https://tools.example/mcp","headers":[{"name":"Authorization","isRequired":true,"default":"secret-not-to-copy"}]}]}},{"server":{"name":"example/private","version":"1","remotes":[{"type":"streamable-http","url":"https://127.0.0.1/mcp"}]}}],"metadata":{"nextCursor":"opaque:cursor"}})).unwrap();
        assert_eq!(page["entries"][0]["url"], "https://tools.example/mcp");
        assert_eq!(
            page["entries"][0]["requiredHeaders"],
            json!(["Authorization"])
        );
        assert!(!page.to_string().contains("secret-not-to-copy"));
        assert_eq!(page["entries"][1]["supported"], false);
        assert_eq!(page["cursor"], "opaque:cursor");
    }
    #[test]
    fn npm_records_pin_versions_and_preserve_argument_boundaries_without_execution() {
        let page=normalize_page(&json!({"servers":[{"server":{"name":"example/local","version":"1.0.0","packages":[{"registryType":"npm","identifier":"@example/mcp","version":"1.2.3","transport":{"type":"stdio"},"packageArguments":[{"type":"positional","value":"folder with spaces"}],"environmentVariables":[{"name":"API_KEY","isRequired":true,"isSecret":true,"default":"do-not-copy"}]}]}}]})).unwrap();
        assert_eq!(
            page["entries"][0]["args"],
            json!(["--yes", "@example/mcp@1.2.3", "folder with spaces"])
        );
        assert_eq!(
            page["entries"][0]["requiredEnvironment"],
            json!(["API_KEY"])
        );
        assert!(!page.to_string().contains("do-not-copy"));
        assert_eq!(page["entries"][0]["requiresManualArguments"], false);
        let incomplete = normalize_page(&json!({"servers":[{"server":{"name":"example/incomplete","version":"1","packages":[{"registryType":"npm","identifier":"@example/mcp","version":"1.2.3","transport":{"type":"stdio"},"packageArguments":[{"type":"positional","value":"{workspace_path}"}]}]}}]})).unwrap();
        assert_eq!(incomplete["entries"][0]["requiresManualArguments"], true);
        for identifier in [
            "-e",
            "file:./target",
            "git+https://bad",
            "name;touch /tmp/x",
            "@scope/name/extra",
        ] {
            assert!(!npm_identifier(identifier));
        }
    }
    #[test]
    fn unsupported_and_inactive_records_do_not_look_ready() {
        let page=normalize_page(&json!({"servers":[{"server":{"name":"old","version":"1"},"_meta":{"io.modelcontextprotocol.registry/official":{"status":"deleted"}}},{"server":{"name":"docker","version":"1","packages":[{"registryType":"oci","identifier":"example/server","transport":{"type":"stdio"}}]}}]})).unwrap();
        assert_eq!(page["entries"].as_array().unwrap().len(), 1);
        assert_eq!(page["entries"][0]["supported"], false);
        assert!(page["entries"][0].get("command").is_none());
        assert!(page["entries"][0].get("url").is_none());
    }
    #[tokio::test]
    #[ignore = "Fetches public metadata from the official MCP Registry; never downloads or runs a server"]
    async fn official_registry_search_returns_current_importable_metadata() {
        let (_tx, mut cancel) = watch::channel(false);
        let page = search("filesystem", None, &mut cancel).await.unwrap();
        assert!(!page["entries"].as_array().unwrap().is_empty());
        assert!(page["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["source"] == "MCP Registry"));
    }
}
