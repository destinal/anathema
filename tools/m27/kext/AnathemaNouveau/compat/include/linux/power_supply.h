/* SPDX-License-Identifier: MIT */
/* no power supply class: nvkm's clk power-source check sees mains power */
#ifndef ANV_LINUX_POWER_SUPPLY_H
#define ANV_LINUX_POWER_SUPPLY_H
static inline int power_supply_is_system_supplied(void) { return 1; }
#endif
