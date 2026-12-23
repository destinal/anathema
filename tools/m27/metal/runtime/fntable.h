// SPDX-License-Identifier: MIT
#pragma once
#import "runtime.h"
#include "../air2spv/abi.h"
#include <string>
#include <vector>

@interface AnaFunctionHandle : AnaObject <MTLFunctionHandle>
- (instancetype)initWithDevice:(AnaDevice *)d name:(NSString *)name number:(uint32_t)n; // its place in the pipeline's list, from 1
- (uint32_t)number;
@end

@interface AnaFunctionTable : AnaObject <MTLVisibleFunctionTable>
- (instancetype)initWithDevice:(AnaDevice *)d count:(NSUInteger)n;
- (AnaBuffer *)buffer;
@end

id<MTLFunctionHandle> anaFunctionHandle(AnaDevice *d, const std::vector<std::string> &linked, NSString *name);
