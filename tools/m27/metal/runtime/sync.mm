// SPDX-License-Identifier: MIT
// sync.mm: MTLFence (nothing to record with one queue and barriers at every encoder end, R4.10.10) and
// MTLEvent / MTLSharedEvent as host-side monotonic values (R4.10.20-24). Command buffers wait for them on their
// queue's submission thread and raise them when the work before the signal completes.
#import "runtime.h"
#include <condition_variable>

@implementation AnaFence
@end

struct AnaListener {
	uint64_t value;
	dispatch_queue_t queue;
	MTLSharedEventNotificationBlock block;
};

@implementation AnaSharedEvent {
	std::mutex _m;
	std::condition_variable _cv;
	uint64_t _value;
	std::vector<AnaListener> _listeners;
}

- (uint64_t)signaledValue
{
	std::lock_guard<std::mutex> g(_m);
	return _value;
}

- (void)setSignaledValue:(uint64_t)v { [self raiseTo:v]; } // a lower value is ignored (R4.10.23)

- (void)raiseTo:(uint64_t)v
{
	std::vector<AnaListener> fire;
	{
		std::lock_guard<std::mutex> g(_m);
		if (v <= _value)
			return;
		_value = v;
		for (auto it = _listeners.begin(); it != _listeners.end();) {
			if (it->value <= v) {
				fire.push_back(*it);
				it = _listeners.erase(it);
			} else
				++it;
		}
	}
	_cv.notify_all();
	for (auto &l : fire) {
		MTLSharedEventNotificationBlock b = l.block;
		dispatch_async(l.queue, ^{ b(self, v); });
	}
}

- (BOOL)waitFor:(uint64_t)value timeoutMS:(uint64_t)ms
{
	std::unique_lock<std::mutex> g(_m);
	if (ms == UINT64_MAX) {
		_cv.wait(g, [&] { return _value >= value; });
		return YES;
	}
	return _cv.wait_for(g, std::chrono::milliseconds(ms), [&] { return _value >= value; });
}

- (BOOL)waitUntilSignaledValue:(uint64_t)value timeoutMS:(uint64_t)ms { return [self waitFor:value timeoutMS:ms]; }

- (void)notifyListener:(MTLSharedEventListener *)listener atValue:(uint64_t)value block:(MTLSharedEventNotificationBlock)block
{
	dispatch_queue_t q = listener.dispatchQueue ? listener.dispatchQueue : dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0);
	uint64_t now;
	{
		std::lock_guard<std::mutex> g(_m);
		now = _value;
		if (now < value) {
			_listeners.push_back({value, q, [block copy]});
			return;
		}
	}
	dispatch_async(q, ^{ block(self, now); }); // already reached: at once (R4.10.24)
}

- (MTLSharedEventHandle *)newSharedEventHandle
{
	// cross-process shared events need state in kernel-shared memory (R4.10.25): not in this step
	anaLog("newSharedEventHandle: cross-process shared events are not implemented yet");
	return nil;
}
@end
