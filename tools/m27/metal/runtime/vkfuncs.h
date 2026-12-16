// SPDX-License-Identifier: MIT
// vkfuncs.h: the Vulkan entry points the runtime uses, loaded at run time (the plugin must load even where no
// Vulkan loader is installed; then the device simply does not appear).
#define ANA_VK_INSTANCE_FUNCS(X)                                                                                \
	X(vkDestroyInstance) X(vkEnumeratePhysicalDevices) X(vkGetPhysicalDeviceProperties)                    \
	X(vkGetPhysicalDeviceProperties2) X(vkGetPhysicalDeviceFeatures2) X(vkGetPhysicalDeviceMemoryProperties) \
	X(vkGetPhysicalDeviceQueueFamilyProperties) X(vkCreateDevice) X(vkGetDeviceProcAddr)                    \
	X(vkEnumerateDeviceExtensionProperties)
#define ANA_VK_DEVICE_FUNCS(X)                                                                                  \
	X(vkDestroyDevice) X(vkGetDeviceQueue) X(vkQueueSubmit) X(vkQueueWaitIdle) X(vkDeviceWaitIdle)          \
	X(vkCreateBuffer) X(vkDestroyBuffer) X(vkGetBufferMemoryRequirements) X(vkAllocateMemory)              \
	X(vkFreeMemory) X(vkBindBufferMemory) X(vkMapMemory) X(vkUnmapMemory) X(vkGetBufferDeviceAddress)      \
	X(vkCreateShaderModule) X(vkDestroyShaderModule) X(vkCreatePipelineLayout) X(vkDestroyPipelineLayout)  \
	X(vkCreateComputePipelines) X(vkDestroyPipeline) X(vkCreatePipelineCache) X(vkDestroyPipelineCache)    \
	X(vkCreateCommandPool) X(vkDestroyCommandPool) X(vkResetCommandPool) X(vkAllocateCommandBuffers)        \
	X(vkFreeCommandBuffers) X(vkBeginCommandBuffer) X(vkEndCommandBuffer) X(vkCmdBindPipeline)             \
	X(vkCmdPushConstants) X(vkCmdDispatch) X(vkCmdDispatchBase) X(vkCmdDispatchIndirect)                   \
	X(vkCmdPipelineBarrier) X(vkCmdCopyBuffer) X(vkCmdFillBuffer) X(vkCmdUpdateBuffer)                     \
	X(vkCreateSemaphore) X(vkDestroySemaphore) X(vkWaitSemaphores) X(vkSignalSemaphore)                    \
	X(vkGetSemaphoreCounterValue) X(vkCreateFence) X(vkDestroyFence) X(vkWaitForFences) X(vkResetFences)
