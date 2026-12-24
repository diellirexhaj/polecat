/* The watchdog of an Uno as plain variables. pins.cpp calls the interrupt by hand. */
#pragma once
#include <stdint.h>
static uint8_t wdtcsr_ = 0, mcusr_ = 0;
static int wdtFed_ = 0;
#define WDTCSR wdtcsr_
#define MCUSR mcusr_
#define WDT_vect watchdogInterrupt
#define ISR(name) void name()
#define _BV(bit) (uint8_t)(1 << (bit))
#define WDP0 0
#define WDP2 2
#define WDE 3
#define WDCE 4
#define WDIE 6
#define WDRF 3
inline void wdt_reset() { wdtFed_++; }
