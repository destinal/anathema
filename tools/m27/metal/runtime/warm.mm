// SPDX-License-Identifier: MIT
// warm.mm: WindowServer's pipelines, made before anybody waits for them. The first login after an install or a new driver found
// none compiled: 30 to 36 were compiled on WindowServer's main thread, 1.2 to 3.5 s in all, the worst (the glass) up to 1.9 s,
// while the desktop stood still (rtx 3050 ti in a vm). warmlist.h says what WindowServer makes in a login: the names of two
// functions of its own libraries and the state of the descriptor. A thread in the background makes them all while the login screen
// is up; what counts is that the driver's compiler ran, its result is then in the pipeline cache and on disk (vk.mm).
// First logins on an rtx 3050 ti: without the list 1.3 to 9.6 s on the main thread, the longest pipeline 0.8 to 7.4 s (six); with
// it 0.3 to 0.7 s and 0.05 to 0.09 s (four).
// Only functions the libraries have under their own name, without constants, are in the list. CoreAnimation makes about 120 more from a few functions
// with up to 70 constants, under names of its own (TimgXc_Isrc). Those were tried ahead as well: 18 to 20 s in the background
// instead of 2, and no less on the main thread (0.3 and 0.4 s, two logins).
// Making the list: plist PipelineRecipes = true, then the lines "recipe ..." of WindowServer's log whose functions the libraries have.
#import "encoders.h"
#import "texture.h"
#include <map>
#include <pthread.h>
#include <sstream>
#include <thread>
#include "warmlist.h"

// V F samples topology rasterized alphaToCoverage alphaToOne depth stencil [c i format blend op opA src dst srcA dstA mask].. [a i format offset buffer].. [l i stride step rate]..
static std::string recipe(MTLRenderPipelineDescriptor *d)
{
	std::ostringstream o;
	o << d.vertexFunction.name.UTF8String << ' ' << (d.fragmentFunction ? d.fragmentFunction.name.UTF8String : "-") << ' ' << d.rasterSampleCount << ' '
	  << d.inputPrimitiveTopology << ' ' << (int)d.rasterizationEnabled << ' ' << (int)d.alphaToCoverageEnabled << ' ' << (int)d.alphaToOneEnabled << ' '
	  << d.depthAttachmentPixelFormat << ' ' << d.stencilAttachmentPixelFormat;
	for (NSUInteger i = 0; i < 8; i++) {
		MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[i];
		if (c.pixelFormat == MTLPixelFormatInvalid) continue;
		o << " c " << i << ' ' << c.pixelFormat << ' ' << (int)c.blendingEnabled << ' ' << c.rgbBlendOperation << ' ' << c.alphaBlendOperation << ' '
		  << c.sourceRGBBlendFactor << ' ' << c.destinationRGBBlendFactor << ' ' << c.sourceAlphaBlendFactor << ' ' << c.destinationAlphaBlendFactor << ' '
		  << c.writeMask;
	}
	if (MTLVertexDescriptor *v = d.vertexDescriptor)
		for (NSUInteger i = 0; i < 31; i++) {
			MTLVertexAttributeDescriptor *a = v.attributes[i];
			MTLVertexBufferLayoutDescriptor *l = v.layouts[i];
			if (a.format != MTLVertexFormatInvalid) o << " a " << i << ' ' << a.format << ' ' << a.offset << ' ' << a.bufferIndex;
			if (l.stride) o << " l " << i << ' ' << l.stride << ' ' << l.stepFunction << ' ' << l.stepRate;
		}
	return o.str();
}

void anaNoteRecipe(MTLRenderPipelineDescriptor *d)
{
	static const bool on = !strcmp(getprogname(), "WindowServer") &&
	                       [[NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"][@"PipelineRecipes"] boolValue];
	// functions with constants or linked ones say more than their name: not in the list
	if (on && !d.vertexLinkedFunctions.functions.count && !d.fragmentLinkedFunctions.functions.count && !d.vertexLinkedFunctions.privateFunctions.count &&
	    !d.fragmentLinkedFunctions.privateFunctions.count)
		anaLog("recipe %s", recipe(d).c_str());
}

static MTLRenderPipelineDescriptor *descriptorOf(const char *line, id<MTLFunction> (^find)(const std::string &))
{
	std::istringstream in(line);
	std::string v, f, kind;
	NSUInteger samples, topology, raster, a2c, a2o, depth, stencil;
	if (!(in >> v >> f >> samples >> topology >> raster >> a2c >> a2o >> depth >> stencil)) return nil;
	MTLRenderPipelineDescriptor *d = [MTLRenderPipelineDescriptor new];
	d.vertexFunction = find(v);
	if (f != "-") d.fragmentFunction = find(f);
	if (!d.vertexFunction || (f != "-" && !d.fragmentFunction)) return nil;
	d.rasterSampleCount = samples;
	d.inputPrimitiveTopology = (MTLPrimitiveTopologyClass)topology;
	d.rasterizationEnabled = raster != 0;
	d.alphaToCoverageEnabled = a2c != 0;
	d.alphaToOneEnabled = a2o != 0;
	d.depthAttachmentPixelFormat = (MTLPixelFormat)depth;
	d.stencilAttachmentPixelFormat = (MTLPixelFormat)stencil;
	MTLVertexDescriptor *vd = nil;
	while (in >> kind) {
		NSUInteger i, x[9] = {};
		const int n = kind == "c" ? 9 : kind == "a" || kind == "l" ? 3 : -1;
		if (n < 0 || !(in >> i) || i >= (kind == "c" ? 8u : 31u)) return nil;
		for (int k = 0; k < n; k++)
			if (!(in >> x[k])) return nil;
		if (kind == "c") {
			MTLRenderPipelineColorAttachmentDescriptor *c = d.colorAttachments[i];
			c.pixelFormat = (MTLPixelFormat)x[0];
			c.blendingEnabled = x[1] != 0;
			c.rgbBlendOperation = (MTLBlendOperation)x[2];
			c.alphaBlendOperation = (MTLBlendOperation)x[3];
			c.sourceRGBBlendFactor = (MTLBlendFactor)x[4];
			c.destinationRGBBlendFactor = (MTLBlendFactor)x[5];
			c.sourceAlphaBlendFactor = (MTLBlendFactor)x[6];
			c.destinationAlphaBlendFactor = (MTLBlendFactor)x[7];
			c.writeMask = (MTLColorWriteMask)x[8];
			continue;
		}
		if (!vd) vd = [MTLVertexDescriptor vertexDescriptor];
		if (kind == "a") {
			vd.attributes[i].format = (MTLVertexFormat)x[0];
			vd.attributes[i].offset = x[1];
			vd.attributes[i].bufferIndex = x[2];
		} else {
			vd.layouts[i].stride = x[0];
			vd.layouts[i].stepFunction = (MTLVertexStepFunction)x[1];
			vd.layouts[i].stepRate = x[2];
		}
	}
	d.vertexDescriptor = vd;
	return d;
}

uint64_t anaWarmListId() // changes with the list
{
	uint64_t h = 14695981039346656037ull;
	for (const char *l : kWarmList)
		for (; *l; l++) h = (h ^ (uint8_t)*l) * 1099511628211ull;
	return h;
}

void anaWarmPipelines(AnaDevice *dev)
{
	static std::once_flag once;
	std::call_once(once, [dev] {
		if (strcmp(getprogname(), "WindowServer") || dev.vk->props.deviceType == VK_PHYSICAL_DEVICE_TYPE_CPU || dev.vk->warmed == anaWarmListId()) return;
		NSDictionary *pl = [NSDictionary dictionaryWithContentsOfFile:@"/Library/Preferences/net.summyt.anathema.metal.plist"];
		if ([pl[@"WarmPipelines"] isKindOfClass:[NSNumber class]] && ![pl[@"WarmPipelines"] boolValue]) return;
		std::thread([dev] {
			pthread_setname_np("anametal warm");
			pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0); // the screen comes first
			const uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
			NSMutableArray<id<MTLLibrary>> *libs = [NSMutableArray array];
			for (NSString *p in @[ @"/System/Library/Frameworks/QuartzCore.framework/Resources/default.metallib",
			                       @"/System/Library/PrivateFrameworks/SkyLight.framework/Resources/SkyLightShaders.air64.metallib",
			                       @"/System/Library/Frameworks/CoreDisplay.framework/Resources/default.metallib" ])
				if (id<MTLLibrary> l = [dev newLibraryWithURL:[NSURL fileURLWithPath:p] error:nil]) [libs addObject:l];
			std::map<std::string, id<MTLFunction>> have;
			auto *known = &have;
			auto find = ^id<MTLFunction>(const std::string &name) {
				auto it = known->find(name);
				if (it != known->end()) return it->second;
				id<MTLFunction> f = nil;
				for (id<MTLLibrary> l in libs)
					if ((f = [l newFunctionWithName:@(name.c_str())])) break;
				return (*known)[name] = f;
			};
			int made = 0, unknown = 0;
			dev.vk->compileHere(true);
			for (const char *line : kWarmList) @autoreleasepool {
				MTLRenderPipelineDescriptor *d = descriptorOf(line, find);
				if (d && [dev newRenderPipelineStateWithDescriptor:d error:nil]) made++;
				else if (unknown++ < 8) anaLog("not made ahead: %s", line);
			}
			dev.vk->compileHere(false);
			dev.vk->warmed = anaWarmListId();
			dev.vk->savePipelineCache();
			anaLog("%d pipelines made ahead in %.1f s, %d not (%lu libraries)", made, (clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - t0) / 1e9, unknown, (unsigned long)libs.count);
		}).detach();
	});
}
