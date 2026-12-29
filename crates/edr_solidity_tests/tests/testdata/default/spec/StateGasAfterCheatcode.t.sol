// SPDX-License-Identifier: MIT OR Apache-2.0
pragma solidity ^0.8.18;

import "ds-test/test.sol";
import "cheats/Vm.sol";

contract Created {
    uint256 public value = 1;
}

contract StateGasAfterCheatcodeTest is DSTest {
    Vm constant vm = Vm(HEVM_ADDRESS);

    // From Amsterdam, creating state is paid from the state gas reservoir. A
    // cheatcode call must hand the reservoir back to the caller.
    function testCreateAfterCheatcode() public {
        vm.addr(1);
        // Enough deployments to need the reservoir.
        for (uint256 i = 0; i < 100; i++) {
            assertEq(new Created().value(), 1);
        }
    }
}
