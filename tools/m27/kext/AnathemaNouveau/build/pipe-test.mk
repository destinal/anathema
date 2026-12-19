# The display pipe's host tests on their own (tests/host/pipe): pipestate.cpp (surface and frame lifetimes, announces,
# flips), surffence.cpp (the surface fence registry) and SURFACE_WRITE_FENCE in gpuconn.cpp, with gpusync.cpp, against
# libc stand-ins (tests/host/pipe/pipe_host.cpp, tests/host/iokit_host.c). No nvkm, nothing from build/nvkm.mk.
#   make -f <path>/build/pipe-test.mk [test|asan|all|clean] [-j8]
#   test: plain build and run; asan: AddressSanitizer + UndefinedBehaviorSanitizer build and run (leaks checked too)
#   PIPE_SEEDS=<n> sets the number of random sequences (default 400); PIPE_VERBOSE=1 prints the drivers' log lines
# SPDX-License-Identifier: MIT

ROOT := $(abspath $(dir $(lastword $(MAKEFILE_LIST)))/..)
OUT ?= $(abspath $(ROOT)/../../../../../out)/pipe-test
CLANG ?= clang
CLANGXX ?= clang++

SRCS_CXX := $(ROOT)/src/kext/pipestate.cpp $(ROOT)/src/kext/surffence.cpp $(ROOT)/src/kext/gpusync.cpp \
	$(ROOT)/src/kext/gpuconn.cpp $(wildcard $(ROOT)/tests/host/pipe/*.cpp)
SRCS_C := $(ROOT)/tests/host/iokit_host.c
HDRS := $(wildcard $(ROOT)/src/kext/*.h) $(wildcard $(ROOT)/glue/*.h) $(wildcard $(ROOT)/tests/host/pipe/*.h) \
	$(wildcard $(ROOT)/tests/host/iokit/*.h) $(wildcard $(ROOT)/tests/host/iokit/*/*.h) $(ROOT)/src/uapi/AnathemaGPU.h

INCS := -I$(ROOT)/tests/host/iokit -I$(ROOT)/src/os -I$(ROOT)/glue -I$(ROOT)/src/kext -I$(ROOT)/tests/host/pipe
WARN := -Wall -Wextra -Wno-unused-parameter -Wno-missing-field-initializers -Wno-unused-function
CXXFLAGS := -std=gnu++17 -O1 -g -fno-omit-frame-pointer -fno-exceptions -fno-rtti $(INCS) $(WARN) -pthread
CFLAGS := -std=gnu11 -O1 -g -fno-omit-frame-pointer $(INCS) -Wall -pthread
SAN := -fsanitize=address,undefined -fno-sanitize-recover=undefined

.PHONY: all test asan clean
all: test asan

$(OUT)/plain/pipe-tests: $(SRCS_CXX) $(SRCS_C) $(HDRS)
	@mkdir -p $(dir $@)
	@$(CLANG) $(CFLAGS) -c $(SRCS_C) -o $(OUT)/plain/iokit_host.o
	@$(CLANGXX) $(CXXFLAGS) $(SRCS_CXX) $(OUT)/plain/iokit_host.o -o $@

$(OUT)/asan/pipe-tests: $(SRCS_CXX) $(SRCS_C) $(HDRS)
	@mkdir -p $(dir $@)
	@$(CLANG) $(CFLAGS) $(SAN) -c $(SRCS_C) -o $(OUT)/asan/iokit_host.o
	@$(CLANGXX) $(CXXFLAGS) $(SAN) $(SRCS_CXX) $(OUT)/asan/iokit_host.o -o $@

# (run in OUT: a crash leaves its core there, not in the source tree)
test: $(OUT)/plain/pipe-tests
	@cd $(dir $<) && ./pipe-tests

asan: $(OUT)/asan/pipe-tests
	@cd $(dir $<) && ASAN_OPTIONS=detect_leaks=1:abort_on_error=1 UBSAN_OPTIONS=print_stacktrace=1 ./pipe-tests

clean:
	rm -rf $(OUT)
