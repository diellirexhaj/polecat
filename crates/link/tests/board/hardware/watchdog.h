/* The watchdog of the Pico. pins.cpp looks whether it is started and fed. */
#pragma once
#include <stdint.h>
extern uint32_t watchdogTime, watchdogFed;
inline void watchdog_enable(uint32_t ms, bool) { watchdogTime = ms; }
inline void watchdog_update() { watchdogFed++; }
