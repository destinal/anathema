/* SPDX-License-Identifier: MIT */
/*
 * Clean-room replacement for include/nvkm/core/oclass.h, which carries no licence notice upstream.
 * Written from its uses in the MIT files of upstream/ only, without reading the original.
 *
 * Derived from: core/object.c (nvkm_object_ctor reads client/engine/handle/object/base.func), core/ioctl.c
 * (oclass.ctor(&oclass, data, size, &object), base.minver/maxver/oclass), core/client.c (designated
 * initializer .oclass/.minver/.ctor of nvkm_sclass, oclass->base.ctor(oclass, data, size, pobject)),
 * engine/dma/base.c (positional nvkm_sclass initializer { minver, maxver, oclass, func, ctor };
 * sclass->engn = <const struct nvkm_sclass *>), engine/device/user.c and engine/disp/chan.c (priv holds a
 * const struct nvkm_device_oclass *; parent is a struct nvkm_object *), engine/fifo/base.c (engn compared with
 * the address of a member of a const func table), core/oproxy.c, core/uevent.c.
 */
#ifndef __NVKM_OCLASS_H__
#define __NVKM_OCLASS_H__
#include <core/os.h>
#include <core/debug.h>
struct nvkm_oclass;
struct nvkm_object;
struct nvkm_object_func;
struct nvkm_client;
struct nvkm_engine;

/* A class an object can create: its version range, class id, the object functions it gets by default and the
 * constructor nvkm calls with the request's argument block. */
struct nvkm_sclass {
	int minver;
	int maxver;
	s32 oclass;
	const struct nvkm_object_func *func;
	int (*ctor)(const struct nvkm_oclass *, void *data, u32 size, struct nvkm_object **);
};

/* A creation request: the class (base), who asks (client, parent), which engine it belongs to, the handle and
 * object id it will be known by, and the constructor to run with private data for it. */
struct nvkm_oclass {
	int (*ctor)(const struct nvkm_oclass *, void *data, u32 size, struct nvkm_object **);
	struct nvkm_sclass base;
	const void *priv;
	const void *engn;
	u32 handle;
	u64 object;
	struct nvkm_client *client;
	struct nvkm_object *parent;
	struct nvkm_engine *engine;
};
#endif
