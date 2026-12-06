// SPDX-License-Identifier: MIT OR Apache-2.0
pragma solidity ^0.8.18;

import {ShanghaiCompat} from "./ShanghaiCompat.t.sol";

contract ShanghaiCompatOverride is ShanghaiCompat {
    /// forge-config: default.evmVersion = "Shanghai"
    function testPush0() public override {
        super.testPush0();
    }

    /// hardhat-config: evmVersion = "shanghai"
    function testPush0Lowercase() public {
        super.testPush0();
    }

    /// hardhat-config: evmVersion = "unknown"
    function testUnknownVersion() public pure {}
}
