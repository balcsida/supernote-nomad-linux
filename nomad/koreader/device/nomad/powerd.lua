-- SPDX-License-Identifier: AGPL-3.0-only
--- The Nomad's battery, from our power chip driver (nomad/pmic-rs). There is no light to steer.
local BasePowerD = require("device/generic/powerd")

local BATTERY = "/sys/class/power_supply/rk817-battery/"

local PowerD = BasePowerD:new{}

function PowerD:getCapacityHW()
    return self:read_int_file(BATTERY .. "capacity")
end

function PowerD:isChargingHW()
    return self:read_str_file(BATTERY .. "status") == "Charging"
end

function PowerD:isChargedHW()
    return self:read_str_file(BATTERY .. "status") == "Full"
end

return PowerD
