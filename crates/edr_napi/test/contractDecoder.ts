import chai, { assert } from "chai";
import chaiAsPromised from "chai-as-promised";
import * as path from "path";
import * as fs from "fs";
import * as os from "os";

import { ContractDecoder } from "..";

chai.use(chaiAsPromised);

// Loading a real Hardhat v3 artifacts directory is covered by
// `js/integration-tests/solidity-tests/test/contractDecoder.ts`.
describe("ContractDecoder", () => {
  describe("fromProject", () => {
    it("creates an empty decoder for a project without build infos", async function () {
      const decoder = await ContractDecoder.fromProject({
        artifactsDir: path.join(__dirname, "does-not-exist"),
      });
      assert.instanceOf(decoder, ContractDecoder);
    });

    it("rejects on invalid build info files", async function () {
      const brokenDir = fs.mkdtempSync(
        path.join(os.tmpdir(), "edr-broken-build-info-")
      );
      try {
        const buildInfoDir = path.join(brokenDir, "build-info");
        fs.mkdirSync(buildInfoDir);
        fs.writeFileSync(path.join(buildInfoDir, "solc-0_8_24-aa.json"), "");
        fs.writeFileSync(
          path.join(buildInfoDir, "solc-0_8_24-aa.output.json"),
          ""
        );

        await assert.isRejected(
          ContractDecoder.fromProject({ artifactsDir: brokenDir }),
          /Failed to parse build info/
        );
      } finally {
        fs.rmSync(brokenDir, { recursive: true, force: true });
      }
    });
  });
});
