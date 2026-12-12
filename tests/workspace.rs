//! Structural guarantees for product crates and the separate fuzz entry points.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

// Authoritative allowed direct workspace edges, including dev/build/target sections.
const BOUNDARIES: &[(&str, &[&str])] = &[
    ("ruphish-domain", &[]),
    ("ruphish-contracts", &["ruphish-domain"]),
    ("ruphish-application", &["ruphish-domain"]),
    (
        "ruphish-adapters",
        &["ruphish-domain", "ruphish-application"],
    ),
    (
        "ruphish-http",
        &["ruphish-application", "ruphish-contracts"],
    ),
    ("ruphish-ui", &["ruphish-contracts", "ruphish-domain"]),
    (
        "ruphish-fuzz",
        &[
            "ruphish-adapters",
            "ruphish-application",
            "ruphish-contracts",
            "ruphish-http",
        ],
    ),
    (
        "ruphish",
        &[
            "ruphish-domain",
            "ruphish-contracts",
            "ruphish-application",
            "ruphish-adapters",
            "ruphish-http",
        ],
    ),
];

const DATABASE_DRIVERS: &[&str] = &[
    "sqlx",
    "sqlx-core",
    "sqlx-sqlite",
    "sqlx-mysql",
    "sqlx-postgres",
    "rusqlite",
    "mysql",
    "mysql_async",
    "postgres",
    "tokio-postgres",
    "diesel",
    "sea-orm",
];

fn product_root() -> Result<PathBuf, std::io::Error> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
}

fn metadata() -> Result<Value, Box<dyn std::error::Error>> {
    let mut command = Command::new(env!("CARGO"));
    command.current_dir(product_root()?).args([
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--offline",
        "--no-deps",
    ]);
    let output = command.output()?;
    assert!(
        output.status.success(),
        "Cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn workspace_dependencies_follow_boundaries_and_stay_inside_product() {
    let metadata = metadata().expect("workspace metadata must load");
    let root = product_root().expect("product root exists");
    let policy: BTreeMap<_, _> = BOUNDARIES.iter().copied().collect();
    let packages = metadata["packages"].as_array().expect("workspace packages");
    let names: BTreeSet<_> = packages
        .iter()
        .map(|p| p["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        policy.keys().copied().collect(),
        "new boundaries require an explicit policy decision"
    );
    for package in packages {
        let name = package["name"].as_str().expect("package name");
        let allowed = policy[name];
        for target in package["targets"].as_array().expect("targets") {
            let path = Path::new(target["src_path"].as_str().expect("target source"));
            assert!(
                path.canonicalize()
                    .expect("target exists")
                    .starts_with(&root),
                "{name} source escapes product: {path:?}"
            );
        }
        for dependency in package["dependencies"].as_array().expect("dependencies") {
            let dependency_name = dependency["name"].as_str().expect("dependency name");
            if policy.contains_key(dependency_name) {
                assert!(
                    allowed.contains(&dependency_name),
                    "forbidden dependency: {name} -> {dependency_name}"
                );
            }
            if let Some(path) = dependency["path"].as_str() {
                assert!(
                    Path::new(path)
                        .canonicalize()
                        .expect("local dependency exists")
                        .starts_with(&root),
                    "{name} depends on a parent/external source path: {path}"
                );
            }
            // Production consumers cannot acquire a driver or bypass the facade.
            // Dev dependencies are reserved for independent fixtures/fault injection.
            if name != "ruphish-adapters" && dependency["kind"] != "dev" {
                assert!(
                    !DATABASE_DRIVERS.contains(&dependency_name),
                    "database driver leaked into {name}: {dependency_name}"
                );
            }
            if matches!(
                name,
                "ruphish-domain" | "ruphish-contracts" | "ruphish-application" | "ruphish-ui"
            ) {
                assert!(
                    !DATABASE_DRIVERS.contains(&dependency_name)
                        && !["axum", "hyper", "lettre", "async-imap"].contains(&dependency_name),
                    "backend dependency leaked into {name}: {dependency_name}"
                );
            }
        }
    }
    for name in ["ruphish-ui", "ruphish-fuzz"] {
        let package = packages
            .iter()
            .find(|p| p["name"] == name)
            .expect("workspace member");
        assert!(
            !metadata["workspace_default_members"]
                .as_array()
                .expect("default members")
                .contains(&package["id"]),
            "{name} must be selected explicitly for its target and features"
        );
    }
}

#[test]
fn member_manifests_inherit_supported_toolchain_and_production_lints() {
    let metadata = metadata().expect("workspace metadata must load");
    let root = product_root().expect("product root exists");
    let toolchain: toml::Value = toml::from_str(
        &fs::read_to_string(root.join("rust-toolchain.toml")).expect("toolchain file"),
    )
    .expect("valid toolchain TOML");
    let channel = toolchain["toolchain"]["channel"]
        .as_str()
        .expect("exact toolchain");
    let version_parts: Vec<_> = channel.split('.').collect();
    assert_eq!(
        version_parts.len(),
        3,
        "use a patch-pinned toolchain rather than floating stable"
    );
    assert!(
        version_parts.iter().all(|p| p.parse::<u32>().is_ok()),
        "stable numeric toolchain required"
    );
    let supported = format!("{}.{}", version_parts[0], version_parts[1]);
    for package in metadata["packages"].as_array().expect("packages") {
        let name = package["name"].as_str().expect("package name");
        assert_eq!(
            package["rust_version"], supported,
            "{name} supported compiler must match the tested toolchain series"
        );
        // The fuzz harness owns assertions and uses its pinned nightly for instrumentation.
        if name == "ruphish-fuzz" {
            continue;
        }
        let manifest: toml::Value = toml::from_str(
            &fs::read_to_string(package["manifest_path"].as_str().expect("manifest path"))
                .expect("manifest exists"),
        )
        .expect("valid manifest TOML");
        assert_eq!(
            manifest["lints"]["workspace"].as_bool(),
            Some(true),
            "{name} must inherit production lint policy"
        );
        assert_eq!(
            manifest["lints"].as_table().expect("lint table").len(),
            1,
            "{name} must not weaken inherited lints locally"
        );
        for field in ["version", "edition", "rust-version", "license", "publish"] {
            assert_eq!(
                manifest["package"][field]["workspace"].as_bool(),
                Some(true),
                "{name} must inherit {field}"
            );
        }
    }
}

#[test]
fn locked_dependencies_retain_the_vendored_recovery_and_template_fixes() {
    let root = product_root().expect("product root exists");
    let lock: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("Cargo.lock")).expect("lockfile exists"))
            .expect("valid lockfile TOML");
    let workspace: toml::Value = toml::from_str(
        &fs::read_to_string(root.join("Cargo.toml")).expect("workspace manifest exists"),
    )
    .expect("valid workspace TOML");
    // The lockfile records the resolved source without loading unrelated targets or fuzz crates.
    let packages = lock["package"].as_array().expect("locked packages");
    for (name, directory, patch_sources) in [
        (
            "sqlx-core",
            "vendor/sqlx-core",
            &["crates-io", "https://github.com/transact-rs/sqlx"][..],
        ),
        ("gtmpl-ng", "vendor/gtmpl-ng", &["crates-io"][..]),
    ] {
        let resolved: Vec<_> = packages
            .iter()
            .filter(|package| package["name"].as_str() == Some(name))
            .collect();
        assert_eq!(
            resolved.len(),
            1,
            "{name} must resolve only to its patched implementation"
        );
        assert!(
            resolved[0].get("source").is_none(),
            "{name} must retain its local patch"
        );
        let vendor = root.join(directory).canonicalize().expect("vendor exists");
        let manifest: toml::Value = toml::from_str(
            &fs::read_to_string(vendor.join("Cargo.toml")).expect("vendor manifest exists"),
        )
        .expect("valid vendor TOML");
        assert_eq!(manifest["package"]["name"].as_str(), Some(name));
        assert_eq!(
            resolved[0]["version"], manifest["package"]["version"],
            "{name} locked version must match the reviewed vendored source"
        );
        for source in patch_sources {
            let path = workspace["patch"][source][name]["path"]
                .as_str()
                .expect("source must retain its path patch");
            assert_eq!(
                root.join(path).canonicalize().expect("patch path exists"),
                vendor,
                "{name} must use the reviewed vendored source until its replacement issue is resolved"
            );
        }
    }
}
