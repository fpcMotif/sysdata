use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

use super::disk;
use super::item::{ReclaimAction, StorageItem};
use super::shell;
use super::support::{self, MEGABYTE, Probe};
use crate::model::{Category, Safety};

const THRESHOLD: i64 = 100 * MEGABYTE;
const OLLAMA_PARENT: &str = "tool-.ollama/models";
const HUGGING_FACE_PARENT: &str = "tool-.cache/huggingface";

#[derive(Default)]
pub struct AIModelProbe;

impl Probe for AIModelProbe {
    fn probe(&self) -> Vec<StorageItem> {
        let environment: HashMap<String, String> = std::env::vars().collect();
        let ollama_root =
            environment.get("OLLAMA_MODELS").map(PathBuf::from).unwrap_or_else(|| disk::home_path(".ollama/models"));
        let hub = hugging_face_hub(&environment);

        let (mut items, hugging_face) = std::thread::scope(|scope| {
            let hugging_face = scope.spawn(|| hugging_face_items(&hub));
            let ollama = ollama_items(&ollama_root, shell::which("ollama").as_deref());
            (ollama, hugging_face.join().unwrap_or_default())
        });
        items.extend(hugging_face);
        let extra = aggregate_if_unreadable(&items, &ollama_root);
        items.extend(extra);
        items.sort_by_key(|item| Reverse(item.size_bytes.unwrap_or(0)));
        items
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OllamaModel {
    name: String,
    own_bytes: i64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OllamaLibrary {
    models: Vec<OllamaModel>,
    shared_bytes: i64,
}

#[derive(Deserialize)]
struct Layer {
    digest: String,
    size: i64,
}

#[derive(Deserialize)]
struct Manifest {
    config: Option<Layer>,
    layers: Option<Vec<Layer>>,
}

struct ParsedManifest {
    name: String,
    layers: Vec<Layer>,
    modified: Option<SystemTime>,
}

fn manifest_files(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            manifest_files(&entry.path(), files);
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
}

fn read_manifest(file: &Path, manifests: &Path) -> Option<ParsedManifest> {
    let text = std::fs::read(file).ok()?;
    let manifest: Manifest = serde_json::from_slice(&text).ok()?;
    let components: Vec<String> = file
        .strip_prefix(manifests)
        .ok()?
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let name = ollama_name(&components)?;
    let modified = std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let mut layers: Vec<Layer> = manifest.config.into_iter().collect();
    layers.extend(manifest.layers.unwrap_or_default());
    Some(ParsedManifest { name, layers, modified })
}

fn read_ollama_library(root: &Path) -> Option<OllamaLibrary> {
    let manifests = root.join("manifests");
    let mut files = Vec::new();
    manifest_files(&manifests, &mut files);
    let parsed: Vec<ParsedManifest> = files.iter().filter_map(|file| read_manifest(file, &manifests)).collect();
    if parsed.is_empty() {
        return None;
    }

    let mut users: HashMap<&str, usize> = HashMap::new();
    let mut sizes: HashMap<&str, i64> = HashMap::new();
    for model in &parsed {
        let digests: HashSet<&str> = model.layers.iter().map(|l| l.digest.as_str()).collect();
        for digest in digests {
            *users.entry(digest).or_default() += 1;
        }
        for layer in &model.layers {
            sizes.insert(&layer.digest, layer.size);
        }
    }
    let size_of = |digest: &str| sizes.get(digest).copied().unwrap_or(0);
    let mut models: Vec<OllamaModel> = parsed
        .iter()
        .map(|model| {
            let digests: HashSet<&str> = model.layers.iter().map(|l| l.digest.as_str()).collect();
            OllamaModel {
                name: model.name.clone(),
                own_bytes: digests.into_iter().filter(|d| users.get(d) == Some(&1)).map(size_of).sum(),
                modified: model.modified,
            }
        })
        .collect();
    models.sort_by(|a, b| a.name.cmp(&b.name));
    let shared_bytes = users.iter().filter(|(_, count)| **count > 1).map(|(digest, _)| size_of(digest)).sum();
    Some(OllamaLibrary { models, shared_bytes })
}

fn ollama_name(components: &[String]) -> Option<String> {
    let count = components.len();
    if count < 4 {
        return None;
    }
    let tag = &components[count - 1];
    let model = &components[count - 2];
    let namespace = &components[count - 3];
    let registry = components[..count - 3].join("/");
    if registry == "registry.ollama.ai" {
        return Some(if namespace == "library" {
            format!("{model}:{tag}")
        } else {
            format!("{namespace}/{model}:{tag}")
        });
    }
    Some(format!("{registry}/{namespace}/{model}:{tag}"))
}

fn ollama_items(root: &Path, ollama: Option<&str>) -> Vec<StorageItem> {
    let Some(library) = read_ollama_library(root) else { return Vec::new() };
    let mut items: Vec<StorageItem> = library
        .models
        .iter()
        .filter(|model| model.own_bytes >= THRESHOLD)
        .map(|model| {
            let name = &model.name;
            let (detail, safety, action) = match ollama {
                None => (
                    format!("Run `ollama rm {name}`. `ollama pull {name}` fetches it again."),
                    Safety::Manual,
                    ReclaimAction::Manual(format!("ollama rm {name}")),
                ),
                Some(executable) => (
                    format!("Removed with `ollama rm`, which needs Ollama running. `ollama pull {name}` fetches it again."),
                    Safety::Review,
                    ReclaimAction::Command {
                        executable: executable.to_owned(),
                        arguments: vec!["rm".to_owned(), name.clone()],
                    },
                ),
            };
            StorageItem::new(
                format!("ai-ollama-{name}"),
                Category::Ai,
                format!("Ollama: {name}"),
                detail,
                Some(model.own_bytes),
                safety,
                action,
            )
            .reveal(root)
            .last_modified(model.modified)
            .hidden_with(OLLAMA_PARENT)
        })
        .collect();
    if library.shared_bytes >= THRESHOLD {
        items.push(
            StorageItem::new(
                "ai-ollama-shared",
                Category::Ai,
                "Ollama: layers shared by several models",
                "Freed on their own when the last model that uses them is removed.",
                Some(library.shared_bytes),
                Safety::Manual,
                ReclaimAction::Manual("Remove the models that use these layers with `ollama rm`.".to_owned()),
            )
            .reveal(root)
            .hidden_with(OLLAMA_PARENT),
        );
    }
    items
}

fn hugging_face_hub(environment: &HashMap<String, String>) -> PathBuf {
    if let Some(hub) = environment.get("HF_HUB_CACHE") {
        return PathBuf::from(hub);
    }
    if let Some(home) = environment.get("HF_HOME") {
        return PathBuf::from(home).join("hub");
    }
    disk::home_path(".cache/huggingface/hub")
}

fn hugging_face_name(folder: &str) -> Option<(String, String)> {
    for kind in ["models", "datasets", "spaces"] {
        let Some(rest) = folder.strip_prefix(kind).and_then(|r| r.strip_prefix("--")) else { continue };
        let repository = rest.replace("--", "/");
        if repository.is_empty() {
            return None;
        }
        return Some((kind[..kind.len() - 1].to_owned(), repository));
    }
    None
}

fn hugging_face_items(hub: &Path) -> Vec<StorageItem> {
    let folders: Vec<(PathBuf, String, (String, String))> = disk::children(hub, false)
        .into_iter()
        .filter(|folder| disk::is_dir(folder))
        .filter_map(|folder| {
            let name = folder.file_name()?.to_string_lossy().into_owned();
            let repository = hugging_face_name(&name)?;
            Some((folder, name, repository))
        })
        .collect();
    let mut items = support::items(folders, |(folder, name, (kind, repository))| {
        support::directory_item(
            StorageItem::new(
                format!("ai-hf-{name}"),
                Category::Ai,
                format!("Hugging Face {kind}: {repository}"),
                "Downloaded from Hugging Face. It is fetched again the next time a program asks for it.",
                None,
                Safety::Review,
                ReclaimAction::RemovePaths(vec![folder.clone()]),
            ),
            &folder,
            THRESHOLD,
        )
        .map(|item| item.hidden_with(HUGGING_FACE_PARENT))
    });
    let xet = hub.parent().unwrap_or(hub).join("xet");
    if let Some(item) = support::directory_item(
        StorageItem::new(
            "ai-hf-xet",
            Category::Ai,
            "Hugging Face download chunks",
            "Chunks kept to speed up downloads. Fetched again when needed.",
            None,
            Safety::Review,
            ReclaimAction::RemovePaths(vec![xet.clone()]),
        ),
        &xet,
        THRESHOLD,
    ) {
        items.push(item);
    }
    items
}

fn aggregate_if_unreadable(items: &[StorageItem], ollama_root: &Path) -> Vec<StorageItem> {
    let mut extra = Vec::new();
    if !items.iter().any(|i| i.id.starts_with("ai-ollama"))
        && let Some(item) = support::directory_item(
            StorageItem::new(
                OLLAMA_PARENT,
                Category::Ai,
                "Ollama models",
                "Downloaded LLM weights. `ollama pull` fetches them again.",
                None,
                Safety::Review,
                ReclaimAction::RemovePaths(vec![ollama_root.to_path_buf()]),
            ),
            ollama_root,
            10 * MEGABYTE,
        )
    {
        extra.push(item);
    }
    let hugging_face = disk::home_path(".cache/huggingface");
    if !items.iter().any(|i| i.id.starts_with("ai-hf"))
        && let Some(item) = support::directory_item(
            StorageItem::new(
                HUGGING_FACE_PARENT,
                Category::Ai,
                "Hugging Face cache",
                "Downloaded models and datasets.",
                None,
                Safety::Review,
                ReclaimAction::RemovePaths(vec![hugging_face.clone()]),
            ),
            &hugging_face,
            10 * MEGABYTE,
        )
    {
        extra.push(item);
    }
    extra
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIGABYTE: i64 = 1_073_741_824;

    struct Library(PathBuf);

    impl Library {
        fn new(models: &[(&str, &[(&str, i64)])]) -> Self {
            let root = support::scratch_dir("ollama");
            std::fs::create_dir_all(&root).expect("create library root");
            for (path, layers) in models {
                let file = root.join("manifests").join(path);
                std::fs::create_dir_all(file.parent().expect("manifest has a parent")).expect("create manifest folder");
                let layers: Vec<String> = layers
                    .iter()
                    .map(|(digest, size)| format!("{{\"digest\":\"sha256:{digest}\",\"size\":{size}}}"))
                    .collect();
                let body = format!(
                    "{{\"config\":{{\"digest\":\"sha256:cfg-{path}\",\"size\":1024}},\"layers\":[{}]}}",
                    layers.join(",")
                );
                std::fs::write(&file, body).expect("write manifest");
            }
            Library(root)
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn components(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn models_are_named_the_way_ollama_names_them() {
        assert_eq!(
            ollama_name(&components(&["registry.ollama.ai", "library", "llama3", "latest"])).as_deref(),
            Some("llama3:latest")
        );
        assert_eq!(
            ollama_name(&components(&["registry.ollama.ai", "someone", "tuned", "q4"])).as_deref(),
            Some("someone/tuned:q4")
        );
        assert_eq!(ollama_name(&components(&["ghcr.io", "team", "model", "1b"])).as_deref(), Some("ghcr.io/team/model:1b"));
        assert_eq!(ollama_name(&components(&["library", "x"])), None);
    }

    #[test]
    fn shared_layers_are_counted_once_and_not_in_either_model() {
        let library = Library::new(&[
            ("registry.ollama.ai/library/llama3/8b", &[("weights", 4 * GIGABYTE), ("a-only", GIGABYTE)]),
            ("registry.ollama.ai/library/llama3/latest", &[("weights", 4 * GIGABYTE), ("b-only", GIGABYTE / 2)]),
        ]);
        let result = read_ollama_library(&library.0).expect("library is readable");
        let own: HashMap<&str, i64> = result.models.iter().map(|m| (m.name.as_str(), m.own_bytes)).collect();
        assert_eq!(own.get("llama3:8b"), Some(&(GIGABYTE + 1024)));
        assert_eq!(own.get("llama3:latest"), Some(&(GIGABYTE / 2 + 1024)));
        assert_eq!(result.shared_bytes, 4 * GIGABYTE);
    }

    #[test]
    fn removal_goes_through_ollama_when_it_is_installed() {
        let library = Library::new(&[("registry.ollama.ai/library/mistral/latest", &[("w", 4 * GIGABYTE)])]);

        let installed = ollama_items(&library.0, Some("/opt/homebrew/bin/ollama"));
        let installed = installed.first().expect("an item with ollama installed");
        assert_eq!(
            installed.action,
            ReclaimAction::Command {
                executable: "/opt/homebrew/bin/ollama".to_owned(),
                arguments: vec!["rm".to_owned(), "mistral:latest".to_owned()],
            }
        );
        assert_eq!(installed.category, Category::Ai);
        assert_eq!(installed.hidden_with.as_deref(), Some(OLLAMA_PARENT));

        let missing = ollama_items(&library.0, None);
        let missing = missing.first().expect("an item without ollama");
        assert!(missing.action.is_manual());
    }

    #[test]
    fn small_models_are_left_out() {
        let library = Library::new(&[("registry.ollama.ai/library/tiny/latest", &[("w", 20 * MEGABYTE)])]);
        assert!(ollama_items(&library.0, None).is_empty());
    }

    #[test]
    fn a_folder_without_manifests_is_not_a_library() {
        let library = Library::new(&[]);
        assert_eq!(read_ollama_library(&library.0), None);
    }

    #[test]
    fn hugging_face_folder_names_become_repositories() {
        assert_eq!(
            hugging_face_name("models--meta-llama--Llama-3.1-8B").map(|n| n.1).as_deref(),
            Some("meta-llama/Llama-3.1-8B")
        );
        assert_eq!(hugging_face_name("models--gpt2").map(|n| n.1).as_deref(), Some("gpt2"));
        assert_eq!(hugging_face_name("datasets--squad").map(|n| n.0).as_deref(), Some("dataset"));
        assert_eq!(hugging_face_name(".locks"), None);
        assert_eq!(hugging_face_name("version.txt"), None);
    }

    #[test]
    fn the_hub_follows_the_environment_the_way_hugging_face_does() {
        let environment = |key: &str, value: &str| HashMap::from([(key.to_owned(), value.to_owned())]);
        assert_eq!(hugging_face_hub(&environment("HF_HUB_CACHE", "/data/hub")), PathBuf::from("/data/hub"));
        assert_eq!(hugging_face_hub(&environment("HF_HOME", "/data/hf")), PathBuf::from("/data/hf/hub"));
        assert!(hugging_face_hub(&HashMap::new()).ends_with(".cache/huggingface/hub"));
    }
}
