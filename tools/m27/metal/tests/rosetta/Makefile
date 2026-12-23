# The layer and mtlref built on a Mac for x86_64, to run under Rosetta on lavapipe beside Apple's own device (tests/rosetta/run.sh)
R ?= $(error R=<work folder>)
S ?= $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/../..)
D := $(R)/deps
O := $(R)/obj
VK := $(D)/Library/Anathema/Vulkan/lib
F := -arch x86_64 -mmacosx-version-min=15.0 -O1 -g0 -std=c++17 -fexceptions -fvisibility=hidden -w -MMD -I$(D)/include -I$(D) -DANA_VULKAN_LIB='"$(VK)"' -D__STDC_CONSTANT_MACROS -D__STDC_FORMAT_MACROS -D__STDC_LIMIT_MACROS
A := $(patsubst %,$(O)/%.o,spvbuilder translate passes cfg insts intrinsics air_intrinsics simd graphics textures fntables)
M := $(patsubst %,$(O)/m_%.o,calltimes twin vk object device buffer argenc pipeline queue sync reflection formats astc texture fntable render)
FW := -framework Foundation -framework Metal -framework IOKit -framework IOSurface -framework QuartzCore -framework CoreGraphics
CI := -framework CoreImage -framework CoreVideo
all: $(R)/libanametal.dylib $(R)/mtlref $(R)/mtlref-native
$(O)/%.o: $(S)/air2spv/%.cpp
	@clang++ $(F) -c $< -o $@
$(O)/m_%.o: $(S)/runtime/%.mm
	@clang++ -x objective-c++ -fobjc-arc $(F) -c $< -o $@
$(R)/libanametal.dylib: $(A) $(M)
	@clang++ -arch x86_64 -mmacosx-version-min=15.0 -dynamiclib -Wl,-dead_strip -o $@ $^ -L$(D)/lib $$(cat $(D)/llvmlibs.txt) $(FW) 2>&1 | grep -v "^ld: warning" || true
	@ls -la $@
H := $(wildcard $(S)/harness/mtlref*.m)
$(R)/mtlref: $(H) $(S)/harness/mtlref.h
	@clang -arch x86_64 -fobjc-arc -O1 -w -o $@ $(H) $(FW) $(CI)
$(R)/mtlref-native: $(H) $(S)/harness/mtlref.h
	@clang -arch arm64 -fobjc-arc -O1 -w -o $@ $(H) $(FW) $(CI)
-include $(A:.o=.d) $(M:.o=.d)
cli: $(R)/air2spv
$(R)/air2spv: $(A) $(S)/air2spv/cli.cpp
	@clang++ $(F) -o $@ $(S)/air2spv/cli.cpp $(A) -L$(D)/lib $$(cat $(D)/llvmlibs.txt) 2>&1 | grep -v "^ld: warning" || true
$(R)/mlscan: $(A) $(S)/harness/mlscan.mm
	@clang++ $(F) -x objective-c++ -fobjc-arc -c $(S)/harness/mlscan.mm -o $(O)/mlscan.o && clang++ -arch x86_64 -mmacosx-version-min=15.0 -o $@ $(O)/mlscan.o $(A) -L$(D)/lib $$(cat $(D)/llvmlibs.txt) $(FW) 2>&1 | grep -v "^ld: warning" || true
