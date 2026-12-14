pub mod artifact;
pub mod cheatcode_errors;
pub mod config;
pub mod error;
pub mod factory;
pub mod l1;
#[cfg(feature = "op")]
pub mod op;
pub mod runner;
pub mod test_results;

use std::{borrow::Cow, path::Path};

use edr_napi_core::solidity::config::BuildInfoAndOutput;
use edr_primitives::Bytes;
use edr_solidity::{
    linker::{LinkOutput, Linker},
    project::{default_build_info_dir, find_build_info_files, load_artifacts, LoadedArtifact},
};
use edr_solidity_tests::{constants::LIBRARY_DEPLOYER, contracts::ContractsByArtifact};
use foundry_compilers::artifacts::{CompactContractBytecodeCow, Libraries};

use crate::solidity_tests::artifact::{Artifact, TestSuiteReference};

/// Compilation artifacts as consumed by the linker, keyed by artifact id.
pub(crate) type ArtifactContracts = Vec<(
    edr_artifact::ArtifactId,
    CompactContractBytecodeCow<'static>,
)>;

pub(crate) struct LinkingOutput {
    pub libs_to_deploy: Vec<Bytes>,
    pub known_contracts: ContractsByArtifact,
}

impl LinkingOutput {
    pub fn link(project_root: &Path, artifact_contracts: ArtifactContracts) -> napi::Result<Self> {
        let linker = Linker::new(project_root, artifact_contracts);

        let LinkOutput {
            libraries,
            libs_to_deploy,
        } = linker
            .link_with_nonce_or_address(
                Libraries::default(),
                LIBRARY_DEPLOYER,
                0,
                linker.contracts.keys(),
            )
            .map_err(|error| napi::Error::from_reason(error.to_string()))?;

        let linked_contracts = linker
            .get_linked_artifacts(&libraries)
            .map_err(|error| napi::Error::from_reason(error.to_string()))?;

        let known_contracts = ContractsByArtifact::new(linked_contracts);

        Ok(LinkingOutput {
            libs_to_deploy,
            known_contracts,
        })
    }
}

/// Converts NAPI artifacts into linker inputs.
pub(crate) fn artifact_contracts_from_napi(
    artifacts: Vec<Artifact>,
) -> napi::Result<ArtifactContracts> {
    artifacts
        .into_iter()
        .map(|artifact| Ok((artifact.id.try_into()?, artifact.contract.try_into()?)))
        .collect()
}

/// The test runner inputs loaded from artifact directories on disk.
pub(crate) struct ProjectInputs {
    /// All of the project's compilation artifacts.
    pub artifact_contracts: ArtifactContracts,
    /// The resolved ids of the test suites to execute.
    pub test_suites: Vec<edr_artifact::ArtifactId>,
    /// The build infos used for stack trace generation.
    pub build_infos: Vec<BuildInfoAndOutput>,
}

/// Loads all artifacts and build infos from the provided artifact directories
/// and resolves the test suite references against them.
pub(crate) fn load_project_inputs(
    artifacts_directories: &[String],
    test_suites: Vec<TestSuiteReference>,
) -> napi::Result<ProjectInputs> {
    let mut artifacts: Vec<LoadedArtifact> = Vec::new();
    let mut build_infos = Vec::new();

    for artifacts_directory in artifacts_directories {
        let artifacts_directory = Path::new(artifacts_directory);

        artifacts.extend(
            load_artifacts(artifacts_directory)
                .map_err(|error| napi::Error::from_reason(error.to_string()))?,
        );

        let build_info_dir = default_build_info_dir(artifacts_directory);
        for build_info in find_build_info_files(&build_info_dir)
            .map_err(|error| napi::Error::from_reason(error.to_string()))?
        {
            let output_path = build_info.output_path.ok_or_else(|| {
                napi::Error::from_reason(format!(
                    "Missing output file for build info '{}' in '{}'",
                    build_info.id,
                    build_info_dir.display()
                ))
            })?;

            let build_info_buffer =
                std::fs::read(&build_info.build_info_path).map_err(|error| {
                    napi::Error::from_reason(format!(
                        "Failed to read '{}': {error}",
                        build_info.build_info_path.display()
                    ))
                })?;
            let output_buffer = std::fs::read(&output_path).map_err(|error| {
                napi::Error::from_reason(format!(
                    "Failed to read '{}': {error}",
                    output_path.display()
                ))
            })?;

            build_infos.push(BuildInfoAndOutput {
                build_info: build_info_buffer.into(),
                output: output_buffer.into(),
            });
        }
    }

    let test_suites = resolve_test_suites(&artifacts, artifacts_directories, test_suites)?;

    let artifact_contracts = artifacts
        .into_iter()
        .map(|artifact| {
            let contract = CompactContractBytecodeCow {
                abi: artifact.contract.abi.map(Cow::Owned),
                bytecode: artifact.contract.bytecode.map(Cow::Owned),
                deployed_bytecode: artifact.contract.deployed_bytecode.map(Cow::Owned),
            };

            (artifact.id, contract)
        })
        .collect();

    Ok(ProjectInputs {
        artifact_contracts,
        test_suites,
        build_infos,
    })
}

/// Resolves test suite references to the ids of the loaded artifacts. The
/// reference's source may be either the user-facing source name or the
/// compiler input source name.
///
/// A reference that matches more than one distinct artifact is rejected.
fn resolve_test_suites(
    artifacts: &[LoadedArtifact],
    artifacts_directories: &[String],
    test_suites: Vec<TestSuiteReference>,
) -> napi::Result<Vec<edr_artifact::ArtifactId>> {
    test_suites
        .into_iter()
        .map(|test_suite| {
            let mut matches: Vec<&edr_artifact::ArtifactId> = Vec::new();
            for artifact in artifacts {
                if artifact.id.name == test_suite.name
                    && (artifact.user_source_name == test_suite.source
                        || artifact.id.source == Path::new(&test_suite.source))
                    && !matches.contains(&&artifact.id)
                {
                    matches.push(&artifact.id);
                }
            }

            match matches.as_slice() {
                [id] => Ok((*id).clone()),
                [] => Err(napi::Error::new(
                    napi::Status::GenericFailure,
                    format!(
                        "Unknown test suite contract: {}:{} (searched artifact directories: {})",
                        test_suite.source,
                        test_suite.name,
                        artifacts_directories.join(", ")
                    ),
                )),
                ids => Err(napi::Error::new(
                    napi::Status::GenericFailure,
                    format!(
                        "Ambiguous test suite contract: {}:{} matches {}",
                        test_suite.source,
                        test_suite.name,
                        ids.iter()
                            .map(|id| id.identifier())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use foundry_compilers::artifacts::CompactContractBytecode;

    use super::*;

    fn artifact(user_source_name: &str, input_source_name: &str, name: &str) -> LoadedArtifact {
        LoadedArtifact {
            id: edr_artifact::ArtifactId {
                name: name.to_string(),
                source: input_source_name.into(),
                version: "0.8.24".parse().unwrap(),
            },
            user_source_name: user_source_name.to_string(),
            contract: CompactContractBytecode::default(),
        }
    }

    /// Writes a minimal `hh3-artifact-1` file for `name` to `artifacts_dir`.
    fn write_artifact(artifacts_dir: &Path, user_source_name: &str, name: &str) {
        let contract_dir = artifacts_dir.join(user_source_name);
        std::fs::create_dir_all(&contract_dir).unwrap();

        let artifact = serde_json::json!({
            "_format": "hh3-artifact-1",
            "contractName": name,
            "sourceName": user_source_name,
            "inputSourceName": format!("project/{user_source_name}"),
            "abi": [],
            "bytecode": "0x6080",
            "deployedBytecode": "0x6001",
            "linkReferences": {},
            "deployedLinkReferences": {},
            "buildInfoId": "solc-0_8_24-aa",
        });
        std::fs::write(
            contract_dir.join(format!("{name}.json")),
            artifact.to_string(),
        )
        .unwrap();
    }

    /// Writes a build info file to `artifacts_dir`, and its output file when
    /// `output` is provided.
    fn write_build_info(artifacts_dir: &Path, id: &str, build_info: &str, output: Option<&str>) {
        let build_info_dir = default_build_info_dir(artifacts_dir);
        std::fs::create_dir_all(&build_info_dir).unwrap();

        std::fs::write(build_info_dir.join(format!("{id}.json")), build_info).unwrap();
        if let Some(output) = output {
            std::fs::write(build_info_dir.join(format!("{id}.output.json")), output).unwrap();
        }
    }

    fn reference(source: &str, name: &str) -> TestSuiteReference {
        TestSuiteReference {
            source: source.to_string(),
            name: name.to_string(),
        }
    }

    #[test]
    fn resolve_test_suites_accepts_either_source_name() {
        let artifacts = [artifact("test/A.t.sol", "project/test/A.t.sol", "A")];

        for source in ["test/A.t.sol", "project/test/A.t.sol"] {
            let ids = resolve_test_suites(&artifacts, &[], vec![reference(source, "A")]).unwrap();
            assert_eq!(ids, vec![artifacts[0].id.clone()]);
        }
    }

    #[test]
    fn resolve_test_suites_accepts_the_same_artifact_loaded_twice() {
        let artifacts = [
            artifact("test/A.t.sol", "project/test/A.t.sol", "A"),
            artifact("test/A.t.sol", "project/test/A.t.sol", "A"),
        ];

        let ids =
            resolve_test_suites(&artifacts, &[], vec![reference("test/A.t.sol", "A")]).unwrap();
        assert_eq!(ids, vec![artifacts[0].id.clone()]);
    }

    #[test]
    fn resolve_test_suites_rejects_ambiguous_references() {
        // The reference matches the first artifact's input source name and
        // the second artifact's user-facing source name.
        let artifacts = [
            artifact("test/A.t.sol", "project/test/A.t.sol", "A"),
            artifact("project/test/A.t.sol", "project/project/test/A.t.sol", "A"),
        ];

        let error = resolve_test_suites(
            &artifacts,
            &[],
            vec![reference("project/test/A.t.sol", "A")],
        )
        .unwrap_err();
        assert_eq!(
            error.reason,
            "Ambiguous test suite contract: project/test/A.t.sol:A matches \
             project/test/A.t.sol:A, project/project/test/A.t.sol:A"
        );
    }

    #[test]
    fn resolve_test_suites_rejects_unknown_references() {
        let artifacts = [artifact("test/A.t.sol", "project/test/A.t.sol", "A")];
        let artifacts_directories = ["artifacts".to_string(), "test-artifacts".to_string()];

        let error = resolve_test_suites(
            &artifacts,
            &artifacts_directories,
            vec![reference("test/A.t.sol", "B")],
        )
        .unwrap_err();
        assert_eq!(
            error.reason,
            "Unknown test suite contract: test/A.t.sol:B (searched artifact directories: \
             artifacts, test-artifacts)"
        );
    }

    #[test]
    fn load_project_inputs_merges_artifact_directories() {
        let temp_dir = tempfile::tempdir().unwrap();
        let contracts_dir = temp_dir.path().join("artifacts");
        let tests_dir = temp_dir.path().join("test-artifacts");

        write_artifact(&contracts_dir, "contracts/Counter.sol", "Counter");
        write_build_info(&contracts_dir, "solc-0_8_24-aa", "contracts", Some("{}"));

        write_artifact(&tests_dir, "test/Counter.t.sol", "CounterTest");
        write_build_info(&tests_dir, "solc-0_8_24-bb", "tests", Some("{}"));

        let inputs = load_project_inputs(
            &[
                contracts_dir.to_str().unwrap().to_string(),
                tests_dir.to_str().unwrap().to_string(),
            ],
            // The suite lives in the second directory.
            vec![reference("test/Counter.t.sol", "CounterTest")],
        )
        .unwrap();

        let artifact_ids: Vec<String> = inputs
            .artifact_contracts
            .iter()
            .map(|(id, _contract)| id.identifier())
            .collect();
        assert_eq!(
            artifact_ids,
            [
                "project/contracts/Counter.sol:Counter",
                "project/test/Counter.t.sol:CounterTest",
            ]
        );

        let test_suite_ids: Vec<String> = inputs
            .test_suites
            .iter()
            .map(edr_artifact::ArtifactId::identifier)
            .collect();
        assert_eq!(test_suite_ids, ["project/test/Counter.t.sol:CounterTest"]);

        let build_infos: Vec<&[u8]> = inputs
            .build_infos
            .iter()
            .map(|build_info| build_info.build_info.as_ref())
            .collect();
        assert_eq!(build_infos, [b"contracts".as_slice(), b"tests".as_slice()]);
    }

    #[test]
    fn load_project_inputs_rejects_build_infos_without_output() {
        let temp_dir = tempfile::tempdir().unwrap();
        let artifacts_dir = temp_dir.path();

        write_build_info(artifacts_dir, "solc-0_8_24-aa", "{}", None);

        let Err(error) =
            load_project_inputs(&[artifacts_dir.to_str().unwrap().to_string()], vec![])
        else {
            panic!("expected the missing output file to be rejected");
        };
        assert!(
            error
                .reason
                .starts_with("Missing output file for build info 'solc-0_8_24-aa' in "),
            "{}",
            error.reason
        );
    }
}
