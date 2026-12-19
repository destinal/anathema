# Builds nouveau's nvkm (the hardware layer) with Anathema's Linux API shim, in two flavours:
#   host:  x86_64 Linux objects + the unit tests (make -f build/nvkm.mk test)
#   kext:  one x86_64 Mach-O object, out/kext/anv-nvkm.o, whose only global definitions are the anv_* API and whose
#          only undefined symbols are the mk_* imports (make -f build/nvkm.mk kext)
# nvkm and the shim never see a system header: both flavours build with -nostdinc against compat/, cleanroom/ and
# the upstream nouveau include directories only. Only tests/host/*.c use libc.
# Run from anywhere: make -f <path>/build/nvkm.mk [host|test|kext|clean] [-j8]

ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/..)
OUT ?= $(abspath $(ROOT)/../../../../../out)
UP := $(ROOT)/upstream/linux/drivers/gpu/drm/nouveau
CLANG ?= clang
LLVM_LINK ?= llvm-link
OPT ?= opt
LLC ?= llc

include $(ROOT)/build/nvkm-sources.mk
include $(ROOT)/build/compat-sources.mk

# include order: shim, clean-room replacements, upstream nouveau include dirs, nvkm dirs
INCS := -I$(ROOT)/compat/include -I$(ROOT)/src/os \
	-I$(ROOT)/cleanroom/include/nvkm -I$(ROOT)/cleanroom/include -I$(ROOT)/cleanroom/nvkm -I$(ROOT)/cleanroom \
	-I$(UP)/include/nvkm -I$(UP)/include -I$(UP)/nvkm -I$(UP)
# warnings nvkm is not written against (the kernel builds it with -Wno-... equivalents)
WARN := -Wall -Wno-unused-function -Wno-unused-variable -Wno-unused-but-set-variable -Wno-sign-compare \
	-Wno-pointer-sign -Wno-missing-field-initializers -Wno-unused-parameter -Wno-gnu-variable-sized-type-not-at-end \
	-Wno-address-of-packed-member -Wno-initializer-overrides -Wno-format-zero-length -Wno-default-const-init-unsafe \
	-Wno-unknown-warning-option -Wno-default-const-init-field-unsafe -Wno-default-const-init-var-unsafe \
	-Werror=implicit-function-declaration -Werror=incompatible-pointer-types -Werror=int-conversion \
	-Werror=return-type -Werror=implicit-int
COMMON := -std=gnu11 -nostdinc -ffreestanding -fno-builtin -fno-strict-aliasing -fno-common -fno-delete-null-pointer-checks \
	-fwrapv -ffile-prefix-map=$(ROOT)=anvnouveau -include $(ROOT)/compat/include/anv_config.h $(INCS) $(WARN)

# HOST_EXTRA: e.g. HOST_EXTRA=-fsanitize=address OUT=<other dir> for a sanitizer run of the tests
HOST_EXTRA ?=
# -MMD -MP: header dependencies (a change to the shim's or a clean-room header rebuilds what includes it)
COMMON += -MMD -MP
HOST_CFLAGS := -target x86_64-linux-gnu $(COMMON) -DANV_HOST -O1 -g -fno-omit-frame-pointer -fPIE $(HOST_EXTRA)
KEXT_CFLAGS := -target x86_64-apple-macos12 $(COMMON) -mkernel -fno-stack-protector -mno-red-zone -O2 \
	-msoft-float -mno-mmx -mno-sse -mno-sse2 -fno-pic -fno-jump-tables -g0 -emit-llvm

# per-source: the clean-room twin of the source's own directory, for quoted includes of a replaced header ("vmm.h")
srcinc = -I$(ROOT)/cleanroom/nvkm/$(patsubst %/,%,$(dir $(1)))

NVKM_HOST_OBJS := $(patsubst %.c,$(OUT)/host/nvkm/%.o,$(NVKM_SRCS))
GLUE_HOST_OBJS := $(patsubst %.c,$(OUT)/host/%.o,$(GLUE_SRCS) $(COMPAT_SRCS))
NVKM_KEXT_BCS := $(patsubst %.c,$(OUT)/kext/bc/nvkm/%.bc,$(NVKM_SRCS))
GLUE_KEXT_BCS := $(patsubst %.c,$(OUT)/kext/bc/%.bc,$(GLUE_SRCS) $(COMPAT_SRCS) $(COMPAT_KEXT_SRCS))

.PHONY: all host kext test clean
all: host kext

$(OUT)/host/nvkm/%.o: $(UP)/nvkm/%.c
	@mkdir -p $(dir $@)
	@$(CLANG) $(HOST_CFLAGS) $(call srcinc,$*) -c $< -o $@
$(OUT)/host/%.o: $(ROOT)/%.c
	@mkdir -p $(dir $@)
	@$(CLANG) $(HOST_CFLAGS) -c $< -o $@
$(OUT)/kext/bc/nvkm/%.bc: $(UP)/nvkm/%.c
	@mkdir -p $(dir $@)
	@$(CLANG) $(KEXT_CFLAGS) $(call srcinc,$*) -c $< -o $@
$(OUT)/kext/bc/%.bc: $(ROOT)/%.c
	@mkdir -p $(dir $@)
	@$(CLANG) $(KEXT_CFLAGS) -c $< -o $@

# ---- host: nvkm + shim as one archive, linked with the libc mk.h and the tests --------------------------------
$(OUT)/host/libnvkm.a: $(NVKM_HOST_OBJS) $(GLUE_HOST_OBJS)
	@rm -f $@
	@ar rcs $@ $^
	@echo "built $@ ($(words $(NVKM_SRCS)) nvkm files)"
host: $(OUT)/host/libnvkm.a

# tests/host/*.c use libc (mk.h on libc, the fake GPU, the runner); tests/host/shim/*.c test the shim from inside
# and are built like nvkm
# src/kext/firmware.c: the kext's firmware store (pinned table, embedded and runtime files, SHA-256; plain C on mk.h),
# with the pinned table generated from tools/firmware.list as the kext's is (no firmware bytes in it)
FWPINS := $(OUT)/host/gen/fwpins.c
$(FWPINS): $(ROOT)/tools/firmware.list $(ROOT)/tools/gen-fwpins.sh
	@$(ROOT)/tools/gen-fwpins.sh $< $@
TEST_SRCS := $(wildcard $(ROOT)/tests/host/*.c) $(ROOT)/src/kext/firmware.c $(FWPINS)
TEST_SHIM_OBJS := $(patsubst $(ROOT)/%.c,$(OUT)/host/%.o,$(wildcard $(ROOT)/tests/host/shim/*.c))
# -I$(UP)/include: the tests decode method streams with the MIT class headers (nvhw/class, nvhw/drf.h)
TEST_CFLAGS := -std=gnu11 -O1 -g -Wall -Wno-unused-function -I$(ROOT)/src/os -I$(ROOT)/glue -I$(ROOT)/tests/host \
	-I$(UP)/include -I$(ROOT)/src/kext -pthread $(HOST_EXTRA)
# the GPU user client's portable part (src/kext/gpusync.cpp, gpuconn.cpp) and its tests, in C++, against the host's
# stand-ins for the IOKit calls they use (tests/host/iokit)
CLANGXX ?= clang++
TEST_CXX_SRCS := $(ROOT)/src/kext/gpusync.cpp $(ROOT)/src/kext/gpuconn.cpp $(ROOT)/src/kext/flipcopy.cpp $(wildcard $(ROOT)/src/kext/surffence.cpp) \
	$(ROOT)/src/kext/pipestate.cpp $(ROOT)/src/kext/dispqueue.cpp $(ROOT)/src/kext/dispsleep.cpp $(ROOT)/src/kext/power.cpp \
	$(ROOT)/src/kext/edid.cpp \
	$(wildcard $(ROOT)/tests/host/*.cpp)
TEST_CXX_OBJS := $(patsubst $(ROOT)/%.cpp,$(OUT)/host/cxx/%.o,$(TEST_CXX_SRCS))
TEST_CXXFLAGS := -std=gnu++17 -O1 -g -Wall -Wno-unused-function -fno-exceptions -fno-rtti -I$(ROOT)/tests/host/iokit \
	-I$(ROOT)/src/os -I$(ROOT)/glue -I$(ROOT)/src/kext -I$(ROOT)/tests/host -I$(UP)/include -pthread $(HOST_EXTRA)
$(OUT)/host/cxx/%.o: $(ROOT)/%.cpp $(wildcard $(ROOT)/src/kext/*.h) $(wildcard $(ROOT)/glue/*.h) $(wildcard $(ROOT)/tests/host/*.h)
	@mkdir -p $(dir $@)
	@$(CLANGXX) $(TEST_CXXFLAGS) -c $< -o $@
$(OUT)/host/anv-tests: $(TEST_SRCS) $(wildcard $(ROOT)/tests/host/*.h) $(ROOT)/src/kext/firmware.h $(TEST_SHIM_OBJS) $(TEST_CXX_OBJS) $(OUT)/host/libnvkm.a
	@$(CLANGXX) $(TEST_CFLAGS) -x c $(TEST_SRCS) -x none $(TEST_SHIM_OBJS) $(TEST_CXX_OBJS) $(OUT)/host/libnvkm.a -o $@ -pthread
test: $(OUT)/host/anv-tests
	@cd $(OUT)/host && ./anv-tests

# ---- kext: bitcode -> one module -> internalize all but anv_* -> one Mach-O object -----------------------------
$(OUT)/kext/anv-nvkm.o: $(NVKM_KEXT_BCS) $(GLUE_KEXT_BCS) $(ROOT)/glue/anv.exports
	$(LLVM_LINK) -o $(OUT)/kext/anv-nvkm.bc $(NVKM_KEXT_BCS) $(GLUE_KEXT_BCS)
	@# pass 1 keeps memcpy & co. (kext_rt.c) alive through dead-code removal; pass 2 makes them internal too
	@# (without dead-code removal), so the code generator's memcpy calls bind to them inside the object
	@cat $(ROOT)/glue/anv.exports $(ROOT)/build/kext-rt.keep > $(OUT)/kext/keep.txt
	$(OPT) -passes='internalize,globaldce,default<O2>' -internalize-public-api-file=$(OUT)/kext/keep.txt \
		$(OUT)/kext/anv-nvkm.bc -o $(OUT)/kext/anv-nvkm-o2.bc
	$(OPT) -passes='internalize' -internalize-public-api-file=$(ROOT)/glue/anv.exports \
		$(OUT)/kext/anv-nvkm-o2.bc -o $(OUT)/kext/anv-nvkm-opt.bc
	$(LLC) -O2 -filetype=obj -mtriple=x86_64-apple-macos12 -relocation-model=static -code-model=kernel \
		$(OUT)/kext/anv-nvkm-opt.bc -o $@.tmp
	@# the contract with the kext: it defines only anv_* and imports only mk_*
	@bad=$$(llvm-nm -u $@.tmp | grep -v '^_mk_' || true); if [ -n "$$bad" ]; then \
		echo "anv-nvkm.o imports more than mk_*: $$bad"; rm -f $@.tmp; exit 1; fi
	@bad=$$(llvm-nm -U --extern-only $@.tmp | awk '{print $$3}' | grep -v '^_anv_' || true); if [ -n "$$bad" ]; then \
		echo "anv-nvkm.o exports more than anv_*: $$bad"; rm -f $@.tmp; exit 1; fi
	@mv $@.tmp $@
	@echo "built $@ ($$(wc -c < $@) bytes; imports: $$(llvm-nm -u $@ | wc -l) mk_* symbols)"
kext: $(OUT)/kext/anv-nvkm.o

-include $(NVKM_HOST_OBJS:.o=.d) $(GLUE_HOST_OBJS:.o=.d) $(NVKM_KEXT_BCS:.bc=.d) $(GLUE_KEXT_BCS:.bc=.d) \
	$(TEST_SHIM_OBJS:.o=.d)

clean:
	rm -rf $(OUT)/host $(OUT)/kext
