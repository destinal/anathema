// SPDX-License-Identifier: MIT
// kept.mm: on the processor, pipeline states are kept and handed out again for an equal descriptor.
// lavapipe compiles shaders with LLVM when a pipeline first draws, 20 to 300 ms each and far more than the drawing takes,
// and forgets the code with the pipeline. RenderBox drops pipelines it has not used for a moment and CoreImage makes the
// same filters again for each picture, so the app icons of a first login were mostly compiling. A pipeline state never
// changes, so an equal descriptor can have the same one. A GPU's driver has its pipeline cache for this (vk.mm).
#include "runtime.h"
#include "vk.h"
#include <CommonCrypto/CommonDigest.h>
#include <mutex>

namespace {
struct Key {
	CC_SHA256_CTX c;
	Key() { CC_SHA256_Init(&c); }
	void num(uint64_t v) { CC_SHA256_Update(&c, &v, sizeof v); }
	void bytes(const void *p, size_t n) { num(n), CC_SHA256_Update(&c, p, (CC_LONG)n); }
	void text(NSString *t) { const char *u = t.UTF8String ?: ""; bytes(u, strlen(u)); }
	void function(id<MTLFunction> f, MTLLinkedFunctions *linked, const char *what)
	{
		std::vector<uint8_t> air = f ? anaFunctionAIR(f) : std::vector<uint8_t>();
		num(f != nil), num(f ? (uint64_t)f.functionType : 0), text(f.name), bytes(air.data(), air.size());
		auto l = anaLinkedFunctions(linked, what);
		num(l.size());
		for (auto &x : l) bytes(x.name.data(), x.name.size()), bytes(x.air.data(), x.air.size());
	}
	NSData *done()
	{
		unsigned char h[CC_SHA256_DIGEST_LENGTH];
		CC_SHA256_Final(h, &c);
		return [NSData dataWithBytes:h length:sizeof h];
	}
};
}

// everything -[AnaRenderPipeline initWithDevice:descriptor:error:] reads
NSData *anaPipelineKey(MTLRenderPipelineDescriptor *d)
{
	Key k;
	k.text(@"render"), k.text(d.label);
	k.function(d.vertexFunction, d.vertexLinkedFunctions, "vertex");
	k.function(d.fragmentFunction, d.fragmentLinkedFunctions, "fragment");
	for (uint64_t v : {(uint64_t)d.rasterSampleCount, (uint64_t)d.rasterizationEnabled, (uint64_t)d.alphaToCoverageEnabled, (uint64_t)d.alphaToOneEnabled,
	                   (uint64_t)d.depthAttachmentPixelFormat, (uint64_t)d.stencilAttachmentPixelFormat, (uint64_t)d.inputPrimitiveTopology})
		k.num(v);
	for (NSUInteger i = 0; i < 8; i++) {
		MTLRenderPipelineColorAttachmentDescriptor *a = d.colorAttachments[i];
		for (uint64_t v : {(uint64_t)a.pixelFormat, (uint64_t)a.blendingEnabled, (uint64_t)a.sourceRGBBlendFactor, (uint64_t)a.destinationRGBBlendFactor,
		                   (uint64_t)a.rgbBlendOperation, (uint64_t)a.sourceAlphaBlendFactor, (uint64_t)a.destinationAlphaBlendFactor,
		                   (uint64_t)a.alphaBlendOperation, (uint64_t)a.writeMask})
			k.num(v);
	}
	MTLVertexDescriptor *vd = d.vertexDescriptor;
	k.num(vd != nil);
	for (NSUInteger i = 0; vd && i < 31; i++)
		for (uint64_t v : {(uint64_t)vd.attributes[i].format, (uint64_t)vd.attributes[i].offset, (uint64_t)vd.attributes[i].bufferIndex,
		                   (uint64_t)vd.layouts[i].stride, (uint64_t)vd.layouts[i].stepFunction, (uint64_t)vd.layouts[i].stepRate})
			k.num(v);
	return k.done();
}

// everything -[AnaComputePipeline initWithDevice:function:descriptor:error:] reads
NSData *anaPipelineKey(MTLComputePipelineDescriptor *d)
{
	Key k;
	k.text(@"compute"), k.text(d.label);
	k.function(d.computeFunction, d.linkedFunctions, "compute");
	k.num(d.maxTotalThreadsPerThreadgroup), k.num(d.threadGroupSizeIsMultipleOfThreadExecutionWidth);
	MTLStageInputOutputDescriptor *si = d.stageInputDescriptor;
	k.num(si != nil), k.num(si.indexBufferIndex), k.num((uint64_t)si.indexType);
	for (NSUInteger i = 0; si && i < 31; i++)
		for (uint64_t v : {(uint64_t)si.attributes[i].format, (uint64_t)si.attributes[i].offset, (uint64_t)si.attributes[i].bufferIndex,
		                   (uint64_t)si.layouts[i].stride, (uint64_t)si.layouts[i].stepFunction, (uint64_t)si.layouts[i].stepRate})
			k.num(v);
	return k.done();
}

id anaKeptPipeline(NSData *key, id (^make)(void))
{
	static const NSUInteger kKept = 512; // RenderBox and CoreImage make about 200 for the icons; the oldest one goes
	static NSMutableDictionary<NSData *, id> *kept = [NSMutableDictionary dictionary];
	static NSMutableArray<NSData *> *order = [NSMutableArray array];
	static std::mutex lock;
	static uint64_t made = 0, again = 0;
	{
		std::lock_guard<std::mutex> g(lock);
		if (id p = kept[key]) {
			if (((++again) & (again - 1)) == 0)
				anaLog("pipelines kept: %llu made, %llu times one was used again", (unsigned long long)made, (unsigned long long)again);
			return p;
		}
	}
	id p = make(); // not under the lock: it takes long, and two at once only cost time
	if (!p)
		return nil;
	std::lock_guard<std::mutex> g(lock);
	made++;
	if (!kept[key]) {
		if (order.count == kKept) {
			[kept removeObjectForKey:order[0]];
			[order removeObjectAtIndex:0];
		}
		[order addObject:key];
		kept[key] = p;
	}
	return p;
}
