#pragma once

// Blocking. Call off the main thread and free the returned JSON with sideb_guest_free.
#include <stdint.h>

typedef void (*SideBProgress)(uintptr_t context, int fd, uintptr_t index, uintptr_t offset, uintptr_t count, uintptr_t length, uint32_t wait_ms, int32_t peer_ms);
void sideb_guest_watch(uintptr_t context);
void sideb_guest_stop(uintptr_t context);
void sideb_guest_request(uintptr_t context, uintptr_t offset);
// json is valid only for the duration of this synchronous callback.
typedef void (*SideBSearchPreview)(uintptr_t context, const char *json);
char *sideb_guest(const char *json, SideBProgress progress, uintptr_t context, SideBSearchPreview preview);
void sideb_guest_free(char *response);
void sideb_guest_cancel(void);
