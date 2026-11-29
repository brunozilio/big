use axum::http::{HeaderMap, StatusCode};
use domain::mcp::{LocalMcp, McpPicked};
use orchestrator::mcp_resources::{Resource, Serve};

use super::{EXTERNAL, Refusal};
use crate::state::Ctx;

const ORIGIN: &str = "MCP";
pub const MEMORY: &str = "memory";
const PROJECT: &str = "project";
const CONNECTION: &str = "connection";
const INPUTS: &[&str] = &[PROJECT, CONNECTION];

pub fn declared() -> Vec<Resource> {
    with_devices(orchestrator::mcp_resources::declared(), &app::declared_devices())
}

fn with_devices(mut declared: Vec<Resource>, devices: &[app::DeclaredDevice]) -> Vec<Resource> {
    for device in devices {
        if !declared.iter().any(|resource| resource.name == device.kind) {
            declared.push(Resource {
                name: device.kind.clone(),
                description: format!("The tools of the paired {} device.", device.kind),
                needs: Vec::new(),
                serves: vec![Serve::Host { host: device.kind.clone(), tools: Vec::new() }],
            });
        }
    }
    declared
}

fn hosted() -> Vec<String> {
    std::iter::once(MEMORY.to_owned()).chain(app::declared_devices().into_iter().map(|device| device.kind)).collect()
}

fn names(declared: &[Resource]) -> String {
    declared.iter().map(|resource| resource.name.as_str()).collect::<Vec<_>>().join(", ")
}

pub fn described(resources: &[&Resource]) -> String {
    let line = |resource: &&Resource| match resource.description.trim() {
        "" => format!("- {}", resource.name),
        description => format!("- {}: {description}", resource.name),
    };
    resources.iter().map(line).collect::<Vec<_>>().join("\n")
}

pub fn wanted<'a>(given: &str, declared: &'a [Resource]) -> Result<Vec<&'a Resource>, Refusal> {
    let mut found: Vec<&Resource> = Vec::new();
    for name in given.split([',', ' ']).map(str::trim).filter(|name| !name.is_empty()) {
        let name = name.to_ascii_lowercase();
        let Some(resource) = declared.iter().find(|resource| resource.name == name) else {
            let told = format!("There is no resource `{name}`; the resources are {}.", names(declared));
            return Err((StatusCode::BAD_REQUEST, told));
        };
        if !found.iter().any(|kept| kept.name == resource.name) {
            found.push(resource);
        }
    }
    if found.is_empty() {
        let all: Vec<&Resource> = declared.iter().collect();
        let told =
            format!("Send the {} header with the resources you want:\n{}", super::resources_header(), described(&all));
        return Err((StatusCode::BAD_REQUEST, told));
    }
    Ok(found)
}

pub struct Asked<'a> {
    pub ctx: &'a Ctx,
    pub headers: &'a HeaderMap,
    pub id: &'a str,
    pub runtime: tokio::runtime::Handle,
}

impl Asked<'_> {
    pub fn parts(&self, resource: &Resource) -> Result<Vec<LocalMcp>, Refusal> {
        self.check(resource)?;
        let chosen = super::connection(self.headers).ok();
        let mut parts = Vec::new();
        let mut connected = false;
        for serve in &resource.serves {
            match serve {
                Serve::Host { host, tools } => parts.push(McpPicked::local(self.host(host)?, tools.clone())),
                Serve::Connector { connector, actions, writes } => {
                    connected = true;
                    let wanted =
                        super::connector::Wanted { provider: connector, actions, writes: *writes, connection: chosen };
                    let known =
                        super::project(self.headers).map(|project| app::env_secrets(&project)).unwrap_or_default();
                    parts.extend(super::connector::local(self.ctx, &wanted, self.runtime.clone(), self.id, known));
                }
            }
        }
        if let Some(chosen) = chosen.filter(|_| connected && parts.is_empty()) {
            let told = format!("No connection named `{chosen}` serves the resource `{}`.", resource.name);
            return Err((StatusCode::BAD_REQUEST, told));
        }
        Ok(parts)
    }

    fn check(&self, resource: &Resource) -> Result<(), Refusal> {
        for need in &resource.needs {
            match need.trim() {
                PROJECT => drop(super::project(self.headers)?),
                CONNECTION => drop(super::connection(self.headers)?),
                other => {
                    let told = format!(
                        "The resource `{}` needs `{other}`, which the app cannot give; it gives {}.",
                        resource.name,
                        INPUTS.join(", ")
                    );
                    return Err((StatusCode::INTERNAL_SERVER_ERROR, told));
                }
            }
        }
        Ok(())
    }

    fn host(&self, name: &str) -> Result<LocalMcp, Refusal> {
        match name {
            MEMORY => {
                let reads = match super::session_reads::find(Some(self.id)) {
                    super::session_reads::Session::Open(reads) => Some(reads),
                    _ => None,
                };
                let owner = crate::scope::session_owner(self.ctx, self.id);
                let viewer = crate::scope::viewer_of(self.ctx, owner.as_deref()).unwrap_or_default();
                Ok(self.ctx.backend.client.memory_mcp(&super::project(self.headers)?, ORIGIN, reads, viewer))
            }
            _ => self.device(name),
        }
    }

    fn device(&self, name: &str) -> Result<LocalMcp, Refusal> {
        let declared = app::declared_devices();
        let Some(device) = declared.iter().find(|device| device.kind == name) else {
            let told = format!(
                "The content asks for `{name}`, which the app does not serve; it serves {}.",
                hosted().join(", ")
            );
            return Err((StatusCode::INTERNAL_SERVER_ERROR, told));
        };
        let ctx = self.ctx;
        let relay: std::sync::Arc<dyn domain::devices::DeviceRelay> = std::sync::Arc::new(crate::relay_service::Relayed::new(
            ctx.backend.devices.clone(),
            device_relay::Settings::configured(&ctx.backend.data),
            ctx.backend.attachments(),
        ));
        let roots = relay.shared();
        let reach = app::DeviceReach {
            session: format!("{EXTERNAL}:{}", self.id),
            roots,
            cwd: ctx.backend.data.clone(),
            ask: None,
        };
        app::device_server(&relay, device, &reach).ok_or_else(|| {
            (StatusCode::INTERNAL_SERVER_ERROR, format!("The {name} device declaration does not load."))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_declared_device_is_also_a_resource_unless_the_content_names_one_already() {
        let device = |kind: &str| app::DeclaredDevice { kind: kind.into(), path: format!("devices/{kind}.ts") };
        let kept = Resource { name: "probe".into(), description: "Own.".into(), needs: vec![], serves: vec![] };
        let found = with_devices(vec![kept], &[device("probe"), device("lamp")]);
        let names: Vec<&str> = found.iter().map(|resource| resource.name.as_str()).collect();
        assert_eq!(names, ["probe", "lamp"]);
        assert_eq!(found[0].description, "Own.");
        assert_eq!(found[1].serves, [Serve::Host { host: "lamp".into(), tools: vec![] }]);
    }

    #[test]
    fn the_header_names_declared_resources_once_each() {
        let resource =
            |name: &str| Resource { name: name.into(), description: String::new(), needs: vec![], serves: vec![] };
        let declared = vec![resource("memory"), resource("browser")];
        let found = wanted("Memory, browser memory", &declared).expect("named");
        assert_eq!(found.iter().map(|resource| resource.name.as_str()).collect::<Vec<_>>(), ["memory", "browser"]);
        let (status, told) = wanted("skills", &declared).expect_err("unknown");
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(told.contains("memory, browser"), "{told}");
        let (_, told) = wanted("", &declared).expect_err("none named");
        assert!(told.contains(super::super::resources_header()) && told.contains("- memory\n- browser"), "{told}");
        let mut memory = declared[0].clone();
        memory.description = "Search memory.".into();
        assert_eq!(described(&[&memory, &declared[1]]), "- memory: Search memory.\n- browser");
    }
}
