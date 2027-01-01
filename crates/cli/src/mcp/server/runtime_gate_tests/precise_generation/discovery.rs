//! Filesystem boundaries for SCIP artifact discovery, symbol sources, and `precise.json`.

use super::*;

#[test]
fn precise_artifact_discovery_is_scoped_to_runtime_scip_directory() {
    let workspace_root = PathBuf::from("/tmp/frigg-runtime-scip-scope");
    let directories = FriggMcpServer::scip_candidate_directories(&workspace_root);

    assert_eq!(directories, [workspace_root.join(".frigg/scip")]);
}

#[test]
fn precise_artifact_discovery_includes_json_and_scip_files() {
    let workspace_root = temp_workspace_root("scip-discovery-extensions");
    let scip_root = workspace_root.join(".frigg/scip");
    fs::create_dir_all(&scip_root).expect("failed to create scip fixture directory");
    fs::write(scip_root.join("a.json"), "{}").expect("failed to write json fixture");
    fs::write(scip_root.join("b.scip"), [0_u8, 1_u8, 2_u8])
        .expect("failed to write protobuf fixture");
    fs::write(scip_root.join("ignored.txt"), "x").expect("failed to write ignored fixture");

    let discovery = FriggMcpServer::collect_scip_artifact_digests(&workspace_root);
    assert_eq!(discovery.artifact_digests.len(), 2);
    assert_eq!(
        discovery
            .artifact_digests
            .iter()
            .map(|digest| digest.path.file_name().and_then(|name| name.to_str()))
            .collect::<Vec<_>>(),
        vec![Some("a.json"), Some("b.scip")]
    );
    assert_eq!(
        discovery
            .artifact_digests
            .iter()
            .map(|digest| digest.format.as_str())
            .collect::<Vec<_>>(),
        vec!["json", "protobuf"]
    );

    let _ = fs::remove_dir_all(workspace_root);
}

#[cfg(unix)]
#[test]
fn precise_artifact_discovery_rejects_symlink_escape() {
    let workspace_root = temp_workspace_root("scip-discovery-symlink-escape");
    let scip_root = workspace_root.join(".frigg/scip");
    fs::create_dir_all(&scip_root).expect("failed to create scip fixture directory");
    let outside_path = workspace_root.with_extension("outside.scip");
    fs::write(&outside_path, [0_u8, 1_u8, 2_u8]).expect("failed to write outside fixture");
    std::os::unix::fs::symlink(&outside_path, scip_root.join("leak.scip"))
        .expect("failed to create symlinked scip fixture");

    let discovery = FriggMcpServer::collect_scip_artifact_digests(&workspace_root);
    assert!(
        discovery.artifact_digests.is_empty(),
        "escaping symlinked SCIP artifacts must not be discovered for ingest"
    );

    let _ = fs::remove_dir_all(workspace_root);
    let _ = fs::remove_file(outside_path);
}

#[test]
fn symbol_corpus_files_have_a_language_with_symbols() {
    let digests = vec![
        FileMetadataDigest {
            path: PathBuf::from("src/lib.rs"),
            size_bytes: 10,
            mtime_ns: Some(1),
        },
        FileMetadataDigest {
            path: PathBuf::from("src/server.php"),
            size_bytes: 20,
            mtime_ns: Some(2),
        },
        FileMetadataDigest {
            path: PathBuf::from("src/app.ts"),
            size_bytes: 30,
            mtime_ns: Some(3),
        },
        FileMetadataDigest {
            path: PathBuf::from("README.md"),
            size_bytes: 40,
            mtime_ns: Some(4),
        },
        FileMetadataDigest {
            path: PathBuf::from("data.proto"),
            size_bytes: 50,
            mtime_ns: Some(5),
        },
    ];

    let (files, has_proto) = FriggMcpServer::symbol_corpus_files(&digests);

    assert!(has_proto);
    assert_eq!(files, [&digests[0], &digests[1], &digests[2]]);
}

#[cfg(unix)]
#[test]
fn precise_config_is_read_only_from_a_regular_file_of_limited_size() {
    let workspace_root = temp_workspace_root("precise-config-file");
    let config = workspace_root.join(".frigg/precise.json");
    let target = workspace_root.join("target.json");
    fs::create_dir_all(workspace_root.join(".frigg")).expect("failed to create state directory");
    std::os::unix::fs::symlink(&target, &config).expect("failed to link the config");
    let disables_rust = || {
        // Opening the FIFO below for reading would block forever without a writer.
        let (sender, receiver) = std::sync::mpsc::channel();
        let root = workspace_root.clone();
        std::thread::spawn(move || {
            let config = FriggMcpServer::load_workspace_precise_config(&root);
            sender.send(FriggMcpServer::workspace_precise_generator_disabled(
                &config, "rust",
            ))
        });
        receiver
            .recv_timeout(Duration::from_secs(20))
            .expect("reading the config should end")
    };

    let mut text = r#"{"precise": {"disabled_generators": ["rust"]}}"#.to_owned();
    fs::write(&target, &text).expect("failed to write config");
    assert!(disables_rust(), "a link to a config file is followed");

    text.push_str(&" ".repeat(1 << 20));
    fs::write(&target, &text).expect("failed to write config");
    assert!(!disables_rust(), "a file above the limit is not used");

    fs::remove_file(&target).expect("failed to remove config");
    let made = std::process::Command::new("mkfifo").arg(&target).status();
    assert!(made.is_ok_and(|status| status.success()));
    assert!(!disables_rust(), "a named pipe is not read");

    let _ = fs::remove_dir_all(workspace_root);
}
