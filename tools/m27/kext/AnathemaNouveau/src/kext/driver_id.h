// driver_id.h: the names the shared OS layer (mk.cpp, persist.cpp) gives this driver in logs, boot arguments, the
// record file and registry properties.
// SPDX-License-Identifier: MIT
#pragma once
#define DRV_TAG "anvnouveau"
#define DRV_ARG(name) "anv_" name
#define DRV_PROP(name) "AnathemaNouveau" name
#define DRV_RECORD "/private/var/db/anathema-nouveau.state"
#define DRV_RECORD_PREV "/private/var/db/anathema-nouveau.prev.state"
#ifndef DRV_BUILD_ID
#define DRV_BUILD_ID "unknown"
#endif
