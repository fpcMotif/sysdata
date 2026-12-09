use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::model::{Category, Safety};
use crate::scan::disk;
use crate::scan::item::{ReclaimAction, StorageItem};
use crate::scan::shell::{self, CommandResult, PROBE_TIMEOUT};
use crate::scan::support::{self, MEGABYTE, Probe};

const WORKING_DIR_LABEL: &str = "com.docker.compose.project.working_dir";
const PROJECT_LABEL: &str = "com.docker.compose.project";

#[derive(Default)]
pub struct DockerProbe;

impl Probe for DockerProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let vms = disk::home_path("Library/Containers/com.docker.docker/Data/vms");
        let Some((docker, df)) = running_docker() else {
            if !disk::exists(&vms) {
                return Vec::new();
            }
            return support::directory_item(
                StorageItem::new(
                    "docker-vm",
                    Category::Docker,
                    "Docker disk image",
                    "Docker is not running, so it cannot be pruned right now.",
                    None,
                    Safety::Manual,
                    ReclaimAction::Manual(
                        "Start Docker Desktop, then:\ndocker system prune -f\ndocker builder prune -f".to_owned(),
                    ),
                ),
                &vms,
                100 * MEGABYTE,
            )
            .into_iter()
            .collect();
        };

        let endpoint = succeeded(&docker, &["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"])
            .map(|result| result.output);
        let engine = endpoint.as_deref().map(|host| engine_data(host, resolve_real_path)).unwrap_or_default();
        let reveal = engine.first().cloned().unwrap_or(vms);
        let mut items = items_from_system_df(&df, &docker, Some(&reveal), &engine);
        if let Some(usage) = endpoint.as_deref().and_then(|host| usage(&docker, host)) {
            items.extend(project_items(&usage, &docker, &engine, project_root));
        }
        items
    }
}

fn running_docker() -> Option<(String, String)> {
    let docker = shell::which("docker")?;
    succeeded(&docker, &["info"])?;
    let df = succeeded(&docker, &["system", "df", "--format", "{{json .}}"])?;
    Some((docker, df.output))
}

fn succeeded(executable: &str, arguments: &[&str]) -> Option<CommandResult> {
    shell::run(executable, arguments, false, Some(PROBE_TIMEOUT)).ok().filter(CommandResult::succeeded)
}

fn resolve_real_path(path: &str) -> String {
    disk::real_path(Path::new(path)).to_string_lossy().into_owned()
}

fn engine_data(endpoint: &str, resolve: impl Fn(&str) -> String) -> Vec<PathBuf> {
    let Some(socket) = endpoint.trim().strip_prefix("unix://") else { return Vec::new() };
    let socket = PathBuf::from(resolve(socket));
    let path = socket.to_string_lossy();
    let parent = socket.parent().unwrap_or(Path::new("/"));
    let grandparent = parent.parent().unwrap_or(Path::new("/"));
    if path.contains("/.colima/") {
        return vec![parent.to_path_buf(), grandparent.join("_lima")];
    }
    if path.contains("/.orbstack/") {
        return vec![parent.to_path_buf(), grandparent.join("data")];
    }
    Vec::new()
}

struct PruneKind {
    docker_type: &'static str,
    id: &'static str,
    name: &'static str,
    detail: &'static str,
    safety: Safety,
    arguments: &'static [&'static str],
}

const PRUNE_KINDS: [PruneKind; 4] = [
    PruneKind {
        docker_type: "Build Cache",
        id: "docker-build-cache",
        name: "Docker build cache",
        detail: "Layers kept to speed up the next build. docker builder prune -a; the next build rebuilds them.",
        safety: Safety::Safe,
        arguments: &["builder", "prune", "-a", "-f"],
    },
    PruneKind {
        docker_type: "Images",
        id: "docker-images",
        name: "Unused Docker images",
        detail: "Images no container uses. docker image prune -a; pulled again when something runs them.",
        safety: Safety::Review,
        arguments: &["image", "prune", "-a", "-f"],
    },
    PruneKind {
        docker_type: "Containers",
        id: "docker-containers",
        name: "Stopped Docker containers",
        detail: "Containers that are not running, with whatever they wrote inside themselves. docker container prune.",
        safety: Safety::Review,
        arguments: &["container", "prune", "-f"],
    },
    PruneKind {
        docker_type: "Local Volumes",
        id: "docker-volumes",
        name: "Unused Docker volumes",
        detail: "Volumes no container is attached to. Databases often keep their data here, so look before deleting. docker volume prune -a.",
        safety: Safety::Review,
        arguments: &["volume", "prune", "-a", "-f"],
    },
];

fn items_from_system_df(output: &str, docker: &str, reveal: Option<&Path>, claims: &[PathBuf]) -> Vec<StorageItem> {
    let reclaimable = reclaimable_by_type(output);
    PRUNE_KINDS
        .iter()
        .filter_map(|kind| {
            let bytes = *reclaimable.get(kind.docker_type).filter(|bytes| **bytes > 0)?;
            let action = ReclaimAction::Command {
                executable: docker.to_owned(),
                arguments: kind.arguments.iter().map(|a| (*a).to_owned()).collect(),
            };
            let item = StorageItem::new(kind.id, Category::Docker, kind.name, kind.detail, Some(bytes), kind.safety, action)
                .also_claims(claims.to_vec());
            Some(match reveal {
                Some(path) => item.reveal(path),
                None => item,
            })
        })
        .collect()
}

fn reclaimable_by_type(output: &str) -> HashMap<String, i64> {
    let mut sizes: HashMap<String, i64> = HashMap::new();
    for line in output.lines() {
        let Ok(row) = serde_json::from_str::<Map<String, Value>>(line) else { continue };
        let (Some(docker_type), Some(text)) =
            (row.get("Type").and_then(Value::as_str), row.get("Reclaimable").and_then(Value::as_str))
        else {
            continue;
        };
        *sizes.entry(docker_type.to_owned()).or_default() += parse_docker_size(text);
    }
    sizes
}

fn parse_docker_size(text: &str) -> i64 {
    let text = text.trim_start();
    let number_end = text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(text.len());
    let Ok(value) = text[..number_end].parse::<f64>() else { return 0 };
    let rest = text[number_end..].trim_start();
    let unit_end = rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len());
    let multiplier = match rest[..unit_end].to_uppercase().as_str() {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => 1.0,
    };
    (value * multiplier) as i64
}

#[derive(Default)]
struct Usage {
    images: Vec<Image>,
    containers: Vec<Container>,
    volumes: Vec<Volume>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Image {
    id: String,
    repo_tags: Option<Vec<String>>,
    size: i64,
    shared_size: i64,
    created: Option<i64>,
}

impl Image {
    fn unique_size(&self) -> i64 {
        if self.shared_size >= 0 { (self.size - self.shared_size).max(0) } else { 0 }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Container {
    id: String,
    #[serde(rename = "ImageID")]
    image_id: Option<String>,
    labels: Option<HashMap<String, String>>,
    state: Option<String>,
}

impl Container {
    fn is_active(&self) -> bool {
        matches!(self.state.as_deref(), Some("running" | "paused" | "restarting"))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Volume {
    #[serde(rename = "Name")]
    _name: String,
    labels: Option<HashMap<String, String>>,
    usage_data: Option<VolumeUsage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct VolumeUsage {
    size: i64,
    ref_count: i64,
}

#[derive(Deserialize)]
struct Listing<T> {
    #[serde(rename = "Items")]
    items: Option<Vec<T>>,
}

fn parse_usage(json: &str) -> serde_json::Result<Usage> {
    let mut root: Map<String, Value> = serde_json::from_str(json)?;
    Ok(Usage {
        images: usage_list(&mut root, "Images", &["ImagesUsage", "ImageUsage"])?,
        containers: usage_list(&mut root, "Containers", &["ContainersUsage", "ContainerUsage"])?,
        volumes: usage_list(&mut root, "Volumes", &["VolumesUsage", "VolumeUsage"])?,
    })
}

fn usage_list<T: DeserializeOwned>(
    root: &mut Map<String, Value>,
    legacy: &str,
    current: &[&str],
) -> serde_json::Result<Vec<T>> {
    for key in current {
        if let Some(value) = root.remove(*key).filter(|v| !v.is_null())
            && let Some(items) = serde_json::from_value::<Listing<T>>(value)?.items
        {
            return Ok(items);
        }
    }
    match root.remove(legacy).filter(|v| !v.is_null()) {
        Some(value) => serde_json::from_value(value),
        None => Ok(Vec::new()),
    }
}

fn usage(docker: &str, host: &str) -> Option<Usage> {
    let socket = socket_path(host)?;
    let version = succeeded(docker, &["version", "--format", "{{.Server.APIVersion}}"])?;
    let api = version.output.trim();
    if api.is_empty() || !api.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let url = format!("http://localhost/v{api}/system/df?verbose=1");
    let df = shell::run(
        "/usr/bin/curl",
        &["--silent", "--fail", "--max-time", "60", "--unix-socket", &socket, &url],
        false,
        Some(Duration::from_secs(70)),
    )
    .ok()
    .filter(CommandResult::succeeded)?;
    parse_usage(&df.output).ok()
}

fn socket_path(host: &str) -> Option<String> {
    let path = host.trim().strip_prefix("unix://")?;
    (!path.is_empty()).then(|| path.to_owned())
}

struct Compose {
    folder: PathBuf,
    container_ids: Vec<String>,
    active_count: usize,
}

fn project_items(
    usage: &Usage,
    docker: &str,
    engine_data: &[PathBuf],
    project_root: impl Fn(&Path) -> PathBuf,
) -> Vec<StorageItem> {
    let mut projects: BTreeMap<&str, Compose> = BTreeMap::new();
    let mut projects_using_image: HashMap<&str, HashSet<&str>> = HashMap::new();
    for container in &usage.containers {
        let project = container.labels.as_ref().and_then(|labels| labels.get(PROJECT_LABEL));
        if let Some(image) = &container.image_id {
            projects_using_image.entry(image).or_default().insert(project.map_or("", String::as_str));
        }
        let Some(project) = project else { continue };
        let Some(dir) = container
            .labels
            .as_ref()
            .and_then(|labels| labels.get(WORKING_DIR_LABEL))
            .filter(|dir| dir.starts_with('/'))
        else {
            continue;
        };
        let compose = projects.entry(project).or_insert_with(|| Compose {
            folder: PathBuf::from(dir),
            container_ids: Vec::new(),
            active_count: 0,
        });
        compose.container_ids.push(container.id.clone());
        if container.is_active() {
            compose.active_count += 1;
        }
    }

    let mut items = Vec::new();
    for (name, compose) in &projects {
        let root = if compose.folder.exists() { project_root(&compose.folder) } else { compose.folder.clone() };
        let folder = disk::abbreviated(&compose.folder);
        let images: Vec<&Image> = usage
            .images
            .iter()
            .filter(|image| {
                projects_using_image.get(image.id.as_str()).is_some_and(|users| users.len() == 1 && users.contains(name))
            })
            .collect();
        let image_bytes: i64 = images.iter().map(|image| image.unique_size()).sum();
        if image_bytes > 0 {
            let references: Vec<String> = images
                .iter()
                .flat_map(|image| {
                    let tags: Vec<String> = image
                        .repo_tags
                        .iter()
                        .flatten()
                        .filter(|tag| tag.as_str() != "<none>:<none>")
                        .cloned()
                        .collect();
                    if tags.is_empty() { vec![image.id.clone()] } else { tags }
                })
                .collect();
            let created = images.iter().filter_map(|image| image.created).max().and_then(epoch);
            let is_running = compose.active_count > 0;
            let (detail, safety, action) = if is_running {
                (
                    format!("{folder}. {} of its containers are running, so its images are in use.", compose.active_count),
                    Safety::Manual,
                    ReclaimAction::Manual(format!("Stop the project first, keeping its volumes:\ndocker compose -p {name} down")),
                )
            } else {
                (
                    format!(
                        "{folder}. Its containers and the images only they use; volumes are kept. docker compose up builds or pulls them again."
                    ),
                    Safety::Review,
                    ReclaimAction::Steps(vec![
                        docker_command(docker, &["container", "rm"], &compose.container_ids),
                        docker_command(docker, &["image", "rm"], &references),
                    ]),
                )
            };
            items.push(
                StorageItem::new(
                    format!("docker-project-images-{name}"),
                    Category::Docker,
                    format!("Docker images: {name}"),
                    detail,
                    Some(image_bytes),
                    safety,
                    action,
                )
                .reveal(&compose.folder)
                .also_claims(engine_data.to_vec())
                .project(&root)
                .built_at(created),
            );
        }

        let volume_bytes: i64 = usage
            .volumes
            .iter()
            .filter(|volume| {
                volume.labels.as_ref().and_then(|labels| labels.get(PROJECT_LABEL)).is_some_and(|p| p == name)
                    && volume.usage_data.as_ref().is_some_and(|data| data.ref_count > 0)
            })
            .map(|volume| volume.usage_data.as_ref().map_or(0, |data| data.size.max(0)))
            .sum();
        if volume_bytes > 0 {
            items.push(
                StorageItem::new(
                    format!("docker-project-volumes-{name}"),
                    Category::Docker,
                    format!("Docker volumes: {name}"),
                    format!("{folder}. Data its containers keep, often a database. Not archived."),
                    Some(volume_bytes),
                    Safety::Manual,
                    ReclaimAction::Manual(format!("Once nothing in it is needed:\ndocker compose -p {name} down --volumes")),
                )
                .reveal(&compose.folder)
                .also_claims(engine_data.to_vec())
                .project(&root),
            );
        }
    }
    items
}

fn docker_command(docker: &str, verb: &[&str], targets: &[String]) -> ReclaimAction {
    ReclaimAction::Command {
        executable: docker.to_owned(),
        arguments: verb.iter().map(|word| (*word).to_owned()).chain(targets.iter().cloned()).collect(),
    }
}

fn epoch(seconds: i64) -> Option<SystemTime> {
    let offset = Duration::from_secs(seconds.unsigned_abs());
    if seconds >= 0 { UNIX_EPOCH.checked_add(offset) } else { UNIX_EPOCH.checked_sub(offset) }
}

fn project_root(folder: &Path) -> PathBuf {
    let stops: HashSet<PathBuf> = ["Desktop", "Documents", "Developer", "Projects", "Projeler"]
        .iter()
        .map(|name| disk::home_path(name))
        .chain([disk::home().to_path_buf()])
        .collect();
    let mut current = folder;
    while !stops.contains(current) && current.as_os_str().len() > 1 {
        if current.join(".git").exists() {
            return current.to_path_buf();
        }
        let Some(parent) = current.parent() else { break };
        current = parent;
    }
    folder.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCKER: &str = "/usr/local/bin/docker";

    const CONTAINERS: &str = r#"[
      {"Id": "c-web", "ImageID": "sha256:web", "SizeRw": 5000,
       "Labels": {"com.docker.compose.project": "shop",
                  "com.docker.compose.project.working_dir": "/tmp/sysdata-docker/shop"}},
      {"Id": "c-db", "ImageID": "sha256:postgres", "SizeRw": 100,
       "Labels": {"com.docker.compose.project": "shop",
                  "com.docker.compose.project.working_dir": "/tmp/sysdata-docker/shop"}},
      {"Id": "c-blog-db", "ImageID": "sha256:postgres",
       "Labels": {"com.docker.compose.project": "blog",
                  "com.docker.compose.project.working_dir": "/tmp/sysdata-docker/blog"}},
      {"Id": "c-loose", "ImageID": "sha256:tool", "Labels": {}}
    ]"#;
    const IMAGES: &str = r#"[
      {"Id": "sha256:web", "RepoTags": ["shop-web:latest", "shop-web:v2"], "Size": 900000000,
       "SharedSize": 200000000, "Created": 1790000000, "Containers": 1},
      {"Id": "sha256:postgres", "RepoTags": ["postgres:16"], "Size": 400000000,
       "SharedSize": 0, "Created": 1700000000, "Containers": 2},
      {"Id": "sha256:tool", "RepoTags": [], "Size": 50000000, "SharedSize": 0, "Containers": 1}
    ]"#;
    const VOLUMES: &str = r#"[
      {"Name": "shop_pgdata", "Labels": {"com.docker.compose.project": "shop"},
       "UsageData": {"Size": 300000000, "RefCount": 1}},
      {"Name": "shop_old", "Labels": {"com.docker.compose.project": "shop"},
       "UsageData": {"Size": 700000000, "RefCount": 0}}
    ]"#;

    fn legacy() -> String {
        format!(
            r#"{{"LayersSize": 1, "Images": {IMAGES}, "Containers": {CONTAINERS}, "Volumes": {VOLUMES}, "BuildCache": []}}"#
        )
    }

    fn current() -> String {
        format!(
            r#"{{"ImagesUsage": {{"TotalSize": 1, "Items": {IMAGES}}},
             "ContainersUsage": {{"TotalSize": 1, "Items": {CONTAINERS}}},
             "VolumesUsage": {{"TotalSize": 1, "Items": {VOLUMES}}},
             "BuildCacheUsage": {{"TotalSize": 0}}}}"#
        )
    }

    fn items_by_id(json: &str) -> HashMap<String, StorageItem> {
        let usage = parse_usage(json).expect("fixture parses");
        project_items(&usage, DOCKER, &[], Path::to_path_buf).into_iter().map(|item| (item.id.clone(), item)).collect()
    }

    const SYSTEM_DF: &str = r#"{"Active":"2","Reclaimable":"1.211GB (45%)","Size":"2.7GB","TotalCount":"10","Type":"Images"}
{"Active":"1","Reclaimable":"0B (0%)","Size":"12.3kB","TotalCount":"3","Type":"Containers"}
{"Active":"1","Reclaimable":"250MB (40%)","Size":"600MB","TotalCount":"4","Type":"Local Volumes"}
{"Active":"0","Reclaimable":"3.1GB","Size":"3.1GB","TotalCount":"56","Type":"Build Cache"}"#;

    #[test]
    fn both_response_shapes_are_read() {
        for json in [legacy(), current()] {
            let usage = parse_usage(&json).expect("fixture parses");
            assert_eq!(usage.images.len(), 3);
            assert_eq!(usage.containers.len(), 4);
            assert_eq!(usage.volumes.len(), 2);
        }
    }

    #[test]
    fn an_image_is_a_projects_only_when_nothing_else_runs_it() {
        let items = items_by_id(&current());
        let shop = &items["docker-project-images-shop"];
        assert_eq!(shop.size_bytes, Some(700_000_000));
        assert_eq!(shop.project.as_deref(), Some(Path::new("/tmp/sysdata-docker/shop")));
        assert_eq!(shop.name, "Docker images: shop");
        assert_eq!(shop.built_at, Some(UNIX_EPOCH + Duration::from_secs(1_790_000_000)));
        assert_eq!(
            shop.action,
            ReclaimAction::Steps(vec![
                ReclaimAction::Command {
                    executable: DOCKER.to_owned(),
                    arguments: ["container", "rm", "c-web", "c-db"].map(String::from).to_vec(),
                },
                ReclaimAction::Command {
                    executable: DOCKER.to_owned(),
                    arguments: ["image", "rm", "shop-web:latest", "shop-web:v2"].map(String::from).to_vec(),
                },
            ])
        );
        assert!(!items.contains_key("docker-project-images-blog"), "postgres is shared, and blog has nothing else");
    }

    #[test]
    fn a_project_that_is_running_is_not_archived_from_here() {
        let json = current().replace(
            r#"{"Id": "c-db", "ImageID": "sha256:postgres","#,
            r#"{"Id": "c-db", "ImageID": "sha256:postgres", "State": "running","#,
        );
        let items = items_by_id(&json);
        let shop = &items["docker-project-images-shop"];
        assert!(shop.action.is_manual());
        assert!(shop.detail.contains("1 of its containers are running"));
    }

    #[test]
    fn only_attached_volumes_are_listed_and_never_archived() {
        let items = items_by_id(&legacy());
        let volumes = &items["docker-project-volumes-shop"];
        assert_eq!(volumes.size_bytes, Some(300_000_000));
        assert!(volumes.action.is_manual());
    }

    #[test]
    fn an_image_without_a_shared_size_claims_nothing() {
        let image = Image { id: "x".to_owned(), repo_tags: None, size: 900, shared_size: -1, created: None };
        assert_eq!(image.unique_size(), 0);
    }

    #[test]
    fn only_a_local_socket_is_asked() {
        assert_eq!(
            socket_path("unix:///Users/me/.docker/run/docker.sock\n").as_deref(),
            Some("/Users/me/.docker/run/docker.sock")
        );
        assert_eq!(socket_path("tcp://10.0.0.5:2376"), None);
        assert_eq!(socket_path("ssh://me@server"), None);
    }

    #[test]
    fn each_kind_is_read_on_its_own() {
        let sizes = reclaimable_by_type(SYSTEM_DF);
        assert_eq!(sizes.get("Images"), Some(&1_211_000_000));
        assert_eq!(sizes.get("Containers"), Some(&0));
        assert_eq!(sizes.get("Local Volumes"), Some(&250_000_000));
        assert_eq!(sizes.get("Build Cache"), Some(&3_100_000_000));
    }

    #[test]
    fn a_kind_with_nothing_to_free_gets_no_row() {
        let ids: HashSet<String> =
            items_from_system_df(SYSTEM_DF, DOCKER, None, &[]).into_iter().map(|item| item.id).collect();
        let expected: HashSet<String> =
            ["docker-images", "docker-volumes", "docker-build-cache"].map(String::from).into_iter().collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn each_row_runs_its_own_prune() {
        let items: HashMap<String, StorageItem> = items_from_system_df(SYSTEM_DF, DOCKER, None, &[])
            .into_iter()
            .map(|item| (item.id.clone(), item))
            .collect();
        assert_eq!(items["docker-build-cache"].safety, Safety::Safe);
        assert_eq!(items["docker-images"].safety, Safety::Review);
        assert_eq!(items["docker-volumes"].safety, Safety::Review);
        assert!(items["docker-volumes"].detail.contains("Databases"));
        match &items["docker-images"].action {
            ReclaimAction::Command { arguments, .. } => assert_eq!(arguments, &["image", "prune", "-a", "-f"]),
            other => panic!("images should prune with docker image prune -a, got {other:?}"),
        }
    }

    #[test]
    fn lower_case_kilobytes_are_read() {
        assert_eq!(parse_docker_size("12.3kB"), 12_300);
    }

    #[test]
    fn colima_and_orbstack_endpoints_name_their_data_folders() {
        let none = |path: &str| path.to_owned();
        assert_eq!(
            engine_data("unix:///Users/a/.colima/default/docker.sock\n", none),
            [PathBuf::from("/Users/a/.colima/default"), PathBuf::from("/Users/a/.colima/_lima")]
        );
        assert_eq!(
            engine_data("unix:///Users/a/.orbstack/run/docker.sock", none),
            [PathBuf::from("/Users/a/.orbstack/run"), PathBuf::from("/Users/a/.orbstack/data")]
        );
        let linked = |path: &str| {
            if path == "/var/run/docker.sock" { "/Users/a/.orbstack/run/docker.sock".to_owned() } else { path.to_owned() }
        };
        assert_eq!(
            engine_data("unix:///var/run/docker.sock", linked),
            [PathBuf::from("/Users/a/.orbstack/run"), PathBuf::from("/Users/a/.orbstack/data")]
        );
        assert!(engine_data("unix:///Users/a/.docker/run/docker.sock", none).is_empty());
        assert!(engine_data("tcp://10.0.0.2:2376", none).is_empty());
    }

    #[test]
    fn the_engine_folder_row_gives_way_to_the_docker_rows() {
        let colima = PathBuf::from("/tmp/sysdata-engine/.colima");
        let folder_row = StorageItem::new(
            "tool-.colima",
            Category::Tools,
            "Colima virtual machine",
            "VM disk.",
            Some(60),
            Safety::Review,
            ReclaimAction::RemovePaths(vec![colima.clone()]),
        )
        .reveal(&colima);
        let profile = colima.join("default");
        let images = items_from_system_df(
            r#"{"Type":"Images","Reclaimable":"1.2GB (45%)"}"#,
            "/usr/bin/docker",
            Some(&profile),
            std::slice::from_ref(&profile),
        );
        assert!(!images.is_empty());

        let kept: Vec<String> =
            crate::scan::without_overlaps([vec![folder_row], images].concat()).into_iter().map(|item| item.id).collect();
        assert!(!kept.iter().any(|id| id == "tool-.colima"));
    }
}
