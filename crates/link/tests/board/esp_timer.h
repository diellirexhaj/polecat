/* The part of the ESP32 timer that the sketch uses. pins.cpp calls the guard by hand. */
#pragma once
#include <stdint.h>
typedef void *esp_timer_handle_t;
typedef struct {
  void (*callback)(void *);
  void *arg;
  int dispatch_method;
  const char *name;
  bool skip_unhandled_events;
} esp_timer_create_args_t;
#define ESP_OK 0
extern void (*guardCall)(void *);
inline int esp_timer_create(const esp_timer_create_args_t *what, esp_timer_handle_t *) { guardCall = what->callback; return ESP_OK; }
inline int esp_timer_start_periodic(esp_timer_handle_t, uint64_t) { return ESP_OK; }
