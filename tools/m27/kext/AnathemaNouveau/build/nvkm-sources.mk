# The upstream nvkm files built for milestone 1 (device init + display on GM20x), the GPU user client (fifo, ce) and
# 3D/compute (gr with secure boot: acr, pmu as the falcon ACR runs on, the falcon library, nvfw), relative to
# upstream/linux/drivers/gpu/drm/nouveau/nvkm. Grouped by subdev; each group lists the GM20x implementation and
# the older generations whose functions it reuses.
NVKM_SRCS := \
  core/client.c core/engine.c core/enum.c core/event.c core/firmware.c core/gpuobj.c core/intr.c core/ioctl.c core/memory.c core/mm.c core/object.c core/oproxy.c core/option.c core/ramht.c core/subdev.c core/uevent.c \
  engine/device/acpi.c engine/device/user.c engine/device/ctrl.c \
  subdev/bar/base.c subdev/bar/nv50.c subdev/bar/gf100.c subdev/bar/g84.c subdev/bar/gm107.c \
  subdev/bios/base.c subdev/bios/bit.c subdev/bios/boost.c subdev/bios/conn.c subdev/bios/cstep.c subdev/bios/dcb.c subdev/bios/disp.c subdev/bios/dp.c subdev/bios/extdev.c subdev/bios/fan.c subdev/bios/gpio.c subdev/bios/i2c.c subdev/bios/iccsense.c subdev/bios/image.c subdev/bios/init.c subdev/bios/M0203.c subdev/bios/M0205.c subdev/bios/M0209.c subdev/bios/mxm.c subdev/bios/npde.c subdev/bios/P0260.c subdev/bios/pcir.c subdev/bios/perf.c subdev/bios/pll.c subdev/bios/pmu.c subdev/bios/power_budget.c subdev/bios/ramcfg.c subdev/bios/rammap.c subdev/bios/shadowacpi.c subdev/bios/shadow.c subdev/bios/shadowpci.c subdev/bios/shadowof.c subdev/bios/shadowramin.c subdev/bios/shadowrom.c subdev/bios/therm.c subdev/bios/timing.c subdev/bios/vmap.c subdev/bios/volt.c subdev/bios/vpstate.c subdev/bios/xpio.c \
  subdev/bus/base.c subdev/bus/gf100.c subdev/bus/hwsq.c \
  subdev/devinit/base.c subdev/devinit/nv04.c subdev/devinit/nv50.c subdev/devinit/gf100.c subdev/devinit/gm107.c subdev/devinit/gm200.c \
  subdev/fb/base.c subdev/fb/ram.c subdev/fb/gf100.c subdev/fb/gm107.c subdev/fb/gm200.c subdev/fb/ramgf100.c subdev/fb/ramgk104.c subdev/fb/ramgm107.c subdev/fb/ramgm200.c subdev/fb/ramgf108.c subdev/fb/gddr5.c subdev/fb/sddr3.c \
  subdev/fuse/base.c subdev/fuse/gm107.c \
  subdev/gpio/base.c subdev/gpio/nv50.c subdev/gpio/g94.c subdev/gpio/gf119.c subdev/gpio/gk104.c \
  subdev/i2c/base.c subdev/i2c/bus.c subdev/i2c/pad.c subdev/i2c/auxch.c subdev/i2c/bit.c subdev/i2c/anx9805.c subdev/i2c/auxg94.c subdev/i2c/auxgf119.c subdev/i2c/auxgm200.c subdev/i2c/busgf119.c subdev/i2c/busnv50.c subdev/i2c/gf119.c subdev/i2c/gk104.c subdev/i2c/gm200.c subdev/i2c/padgf119.c subdev/i2c/padgm200.c subdev/i2c/padg94.c \
  subdev/instmem/base.c subdev/instmem/nv04.c subdev/instmem/nv50.c \
  subdev/ltc/base.c subdev/ltc/gf100.c subdev/ltc/gk104.c subdev/ltc/gm107.c subdev/ltc/gm200.c \
  subdev/mc/base.c subdev/mc/nv04.c subdev/mc/nv17.c subdev/mc/nv50.c subdev/mc/gt215.c subdev/mc/gf100.c subdev/mc/gk104.c subdev/mc/gk20a.c \
  subdev/mmu/base.c subdev/mmu/gf100.c subdev/mmu/gm200.c subdev/mmu/mem.c subdev/mmu/memgf100.c subdev/mmu/vmm.c subdev/mmu/vmmnv04.c subdev/mmu/vmmgf100.c subdev/mmu/vmmgk104.c subdev/mmu/vmmgm200.c \
  subdev/pci/base.c subdev/pci/pcie.c subdev/pci/nv40.c subdev/pci/g84.c subdev/pci/nv46.c subdev/pci/g92.c subdev/pci/gf100.c subdev/pci/gk104.c subdev/pci/agp.c \
  subdev/privring/gf100.c subdev/privring/gk104.c subdev/privring/gm200.c \
  subdev/timer/base.c subdev/timer/nv04.c subdev/timer/gk20a.c \
  subdev/top/base.c subdev/top/gk104.c \
  subdev/clk/pllnv04.c subdev/clk/pllgt215.c \
  engine/disp/base.c engine/disp/chan.c engine/disp/conn.c engine/disp/dp.c engine/disp/head.c engine/disp/ior.c engine/disp/outp.c engine/disp/hdmi.c engine/disp/uconn.c engine/disp/udisp.c engine/disp/uhead.c engine/disp/uoutp.c engine/disp/vga.c engine/disp/nv50.c engine/disp/g84.c engine/disp/g94.c engine/disp/gt200.c engine/disp/gt215.c engine/disp/gf119.c engine/disp/gk104.c engine/disp/gk110.c engine/disp/gm107.c engine/disp/gm200.c \
  engine/dma/base.c engine/dma/user.c engine/dma/usernv50.c engine/dma/usergf100.c engine/dma/usergf119.c engine/dma/gf119.c \
  engine/fifo/base.c engine/fifo/cgrp.c engine/fifo/chan.c engine/fifo/chid.c engine/fifo/runl.c engine/fifo/runq.c engine/fifo/ucgrp.c engine/fifo/uchan.c engine/fifo/nv04.c engine/fifo/nv50.c engine/fifo/gf100.c engine/fifo/gk104.c engine/fifo/gk110.c engine/fifo/gk208.c engine/fifo/gm107.c engine/fifo/gm200.c \
  engine/ce/gk104.c engine/ce/gm200.c \
  falcon/base.c falcon/cmdq.c falcon/fw.c falcon/gm200.c falcon/msgq.c falcon/qmgr.c falcon/v1.c \
  nvfw/acr.c nvfw/flcn.c nvfw/fw.c nvfw/hs.c nvfw/ls.c \
  subdev/acr/base.c subdev/acr/gm200.c subdev/acr/lsfw.c \
  subdev/pmu/base.c subdev/pmu/gt215.c subdev/pmu/gf100.c subdev/pmu/gm200.c \
  engine/gr/base.c engine/gr/nv50.c engine/gr/ctxnv50.c engine/gr/gf100.c engine/gr/gf104.c engine/gr/gf108.c engine/gr/gf117.c engine/gr/gf119.c \
  engine/gr/gk104.c engine/gr/gk110.c engine/gr/gk208.c engine/gr/gk20a.c engine/gr/gm107.c engine/gr/gm200.c \
  engine/gr/ctxgf100.c engine/gr/ctxgf104.c engine/gr/ctxgf108.c engine/gr/ctxgf110.c engine/gr/ctxgf117.c engine/gr/ctxgf119.c engine/gr/ctxgk104.c \
  engine/gr/ctxgk110.c engine/gr/ctxgk208.c engine/gr/ctxgk20a.c engine/gr/ctxgm107.c engine/gr/ctxgm200.c \

