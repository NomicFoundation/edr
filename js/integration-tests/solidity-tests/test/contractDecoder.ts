import assert from "node:assert/strict";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { before, describe, it } from "node:test";
import { ContractDecoder } from "@nomicfoundation/edr";
import { TestContext } from "./testContext.js";

const ARTIFACTS_DIR = path.join(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
  "artifacts"
);

describe("ContractDecoder.fromProject", () => {
  before(async () => {
    // Builds the project, which writes the artifacts directory.
    await TestContext.setup();
  });

  it("loads build infos from an artifacts directory", async function () {
    const decoder = await ContractDecoder.fromProject({
      artifactsDir: ARTIFACTS_DIR,
    });
    assert.ok(decoder instanceof ContractDecoder);
  });

  it("accepts an explicit build info directory", async function () {
    const decoder = await ContractDecoder.fromProject({
      artifactsDir: ARTIFACTS_DIR,
      buildInfoDir: path.join(ARTIFACTS_DIR, "build-info"),
      ignoreContracts: false,
    });
    assert.ok(decoder instanceof ContractDecoder);
  });
});
