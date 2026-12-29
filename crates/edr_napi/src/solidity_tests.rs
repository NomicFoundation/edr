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
    project,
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
    let test_suites: Vec<_> = test_suites
        .into_iter()
        .map(|test_suite| project::TestSuiteReference {
            source: test_suite.source,
            name: test_suite.name,
        })
        .collect();

    let project::ProjectInputs {
        artifacts,
        test_suites,
        build_infos,
    } = project::load_project_inputs(artifacts_directories, &test_suites)
        .map_err(|error| napi::Error::from_reason(error.to_string()))?;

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

    let build_infos = build_infos
        .into_iter()
        .map(|build_info| BuildInfoAndOutput {
            build_info: build_info.build_info.into(),
            output: build_info.output.into(),
        })
        .collect();

    Ok(ProjectInputs {
        artifact_contracts,
        test_suites,
        build_infos,
    })
}
