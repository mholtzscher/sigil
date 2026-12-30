#define _POSIX_C_SOURCE 200809L
// Linux offscreen celebration renderer behind native/host/celebration.blood:
// one opaque handle owns one wgpu-native v29 instance/device/pipeline and
// renders the caller's WGSL (vs_main/fs_main, @group(0) @binding(0) uniform)
// as RGBA8Unorm straight-alpha bytes. No global mutable state, no surface,
// no application logic; the Blood worker for a handle is serial, distinct
// handles are independent. Without the staged webgpu headers (the staged
// Linux build adds them via the wgpu-clang wrapper) every entry point fails
// closed, exactly like the stock UI renderer-less build.
//
// The error-scope, checked-encoder and async-wait patterns below are
// adapted from the pinned UI Linux renderer (pkg/ui/linux/wgpu_linux.c
// in the .26 Blood package, same project): wgpu-native answers each
// PopErrorScope before it returns, an invalid encoder handle can come
// back non-null and must never be finished or submitted, and async
// callbacks are matched with heap wait states that outlive a timeout.
// This file is a separate narrow binding, not a copy of that renderer.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#if defined(__has_include) && __has_include(<webgpu/webgpu.h>) && __has_include(<webgpu/wgpu.h>)
#define FX_HAS_WGPU 1
#else
#define FX_HAS_WGPU 0
#endif

#if !FX_HAS_WGPU

#include <errno.h>

uint64_t sigil_fx_create(const uint8_t *source, size_t source_len, uint64_t width, uint64_t height);
bool sigil_fx_render(uint64_t handle, uint64_t elapsed_ms, uint8_t *out, size_t out_len);
void sigil_fx_release(uint64_t handle);

uint64_t sigil_fx_create(const uint8_t *source, size_t source_len, uint64_t width, uint64_t height) {
    (void)source;
    (void)source_len;
    (void)width;
    (void)height;
    errno = ENOSYS;
    return 0u;
}

bool sigil_fx_render(uint64_t handle, uint64_t elapsed_ms, uint8_t *out, size_t out_len) {
    (void)handle;
    (void)elapsed_ms;
    (void)out;
    (void)out_len;
    return false;
}

void sigil_fx_release(uint64_t handle) {
    (void)handle;
}

#else

#include <stdatomic.h>
#include <stdlib.h>
#include <time.h>
#include <webgpu/webgpu.h>
#include <webgpu/wgpu.h>

enum {
    FX_SOURCE_MAX = 65536,
    FX_DIM_MAX = 4096,
    FX_PIXELS_MAX = 2073600,
    // Hard caps per wait, all far below any celebration effect: a stuck
    // adapter/device/map request fails the renderer instead of stalling
    // the dedicated worker (and, through it, quit) for many seconds.
    FX_ADAPTER_WAIT_MS = 1000,
    FX_DEVICE_WAIT_MS = 1000,
    FX_MAP_WAIT_MS = 3000,
};

// The 32-byte uniform block the celebration WGSL preludes declare:
// pixel_size, layer_offset, layer_size, elapsed seconds, pad.
typedef struct {
    float pixel_size[2];
    float layer_offset[2];
    float layer_size[2];
    float elapsed;
    float pad;
} FxUniforms;

_Static_assert(sizeof(FxUniforms) == 32u, "celebration uniforms must be 32 bytes");

// Device-lost / uncaptured-error latch. The device callbacks only store
// an atomic and own no reference: the holder drops its reference only
// after releasing the device, and async wait states retain their own.
typedef struct {
    atomic_uint refs;
    atomic_bool failed;
} FxState;

static FxState *fx_state_retain(FxState *s) {
    if (s) atomic_fetch_add_explicit(&s->refs, 1u, memory_order_relaxed);
    return s;
}

static void fx_state_release(FxState *s) {
    if (s && atomic_fetch_sub_explicit(&s->refs, 1u, memory_order_acq_rel) == 1u) {
        free(s);
    }
}

static void on_fx_failed(WGPUStringView msg, void *u1) {
    (void)msg;
    FxState *s = (FxState *)u1;
    if (s) atomic_store_explicit(&s->failed, true, memory_order_release);
}

static void on_fx_device_lost(WGPUDevice const *d, WGPUDeviceLostReason reason, WGPUStringView msg, void *u1, void *u2) {
    (void)d;
    (void)reason;
    (void)u2;
    on_fx_failed(msg, u1);
}

static void on_fx_error(WGPUDevice const *d, WGPUErrorType type, WGPUStringView msg, void *u1, void *u2) {
    (void)d;
    (void)type;
    (void)u2;
    on_fx_failed(msg, u1);
}

typedef struct Fx {
    WGPUInstance instance;
    WGPUAdapter adapter;
    WGPUDevice device;
    WGPUQueue queue;
    WGPUBindGroupLayout bind_group_layout;
    WGPUPipelineLayout pipeline_layout;
    WGPURenderPipeline pipeline;
    WGPUBuffer uniform_buffer;
    WGPUBindGroup bind_group;
    WGPUTexture target_texture;
    WGPUTextureView target_view;
    WGPUBuffer readback_buffer;
    FxState *state;
    uint32_t width;
    uint32_t height;
    uint32_t bytes_per_row; // padded to the 256-byte copy alignment
    uint64_t staging_bytes;
    // Set once the context is unusable (map timeout/failure, invalid
    // encoder or recording failure): every later render refuses at
    // once instead of recreating buffers or waiting again.
    bool failed;
} Fx;

// True when the device side has reported loss/error, or this context
// was already dropped. Serial worker only: plain bool is not raced.
static bool fx_dead(const Fx *fx) {
    return !fx || fx->failed || !fx->state ||
           atomic_load_explicit(&fx->state->failed, memory_order_acquire);
}

static uint64_t fx_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)ts.tv_nsec / 1000000u;
}

// Bounded wait for a spontaneous callback: process events (and poll the
// device when one exists) until done or the deadline passes.
static bool fx_wait_done(WGPUInstance instance, WGPUDevice device, atomic_bool *done, uint64_t timeout_ms) {
    uint64_t deadline = fx_now_ms() + timeout_ms;
    while (!atomic_load_explicit(done, memory_order_acquire)) {
        if (fx_now_ms() >= deadline) return false;
        if (instance) wgpuInstanceProcessEvents(instance);
        if (atomic_load_explicit(done, memory_order_acquire)) break;
        if (device) wgpuDevicePoll(device, false, NULL);
        struct timespec ts = { 0, 1000000L };
        nanosleep(&ts, NULL);
    }
    return true;
}

// One heap wait state shape for the adapter/device/map requests, with
// two references (caller + callback). Each also owns one extra instance
// reference so a callback arriving after a timeout releases its handle
// against a live instance; if none ever arrives, that one wait state
// and instance simply leak on the already-failed path instead of
// touching freed memory.
typedef enum { FXW_ADAPTER, FXW_DEVICE, FXW_MAP } FxWaitKind;

typedef struct FxWait {
    atomic_uint refs;
    atomic_bool done;
    FxWaitKind kind;
    void *handle; // adapter, device or buffer, per kind
    WGPUMapAsyncStatus map_status;
    WGPUInstance instance;
    FxState *state;
} FxWait;

static FxWait *fx_wait_new(FxWaitKind kind, WGPUInstance instance, FxState *state) {
    FxWait *w = calloc(1, sizeof(*w));
    if (!w) return NULL;
    atomic_init(&w->refs, 2u);
    atomic_init(&w->done, false);
    w->kind = kind;
    w->map_status = (WGPUMapAsyncStatus)0;
    wgpuInstanceAddRef(instance);
    w->instance = instance;
    w->state = fx_state_retain(state);
    return w;
}

static void fx_wait_release(FxWait *w) {
    if (atomic_fetch_sub_explicit(&w->refs, 1u, memory_order_acq_rel) == 1u) {
        switch (w->kind) {
            case FXW_ADAPTER:
                if (w->handle) wgpuAdapterRelease((WGPUAdapter)w->handle);
                break;
            case FXW_DEVICE:
                if (w->handle) wgpuDeviceRelease((WGPUDevice)w->handle);
                break;
            case FXW_MAP:
                if (w->handle) {
                    if (w->map_status == WGPUMapAsyncStatus_Success) {
                        wgpuBufferUnmap((WGPUBuffer)w->handle);
                    }
                    wgpuBufferRelease((WGPUBuffer)w->handle);
                }
                break;
        }
        if (w->instance) wgpuInstanceRelease(w->instance);
        fx_state_release(w->state);
        free(w);
    }
}

// Claims the handle out of a completed wait; call only when done fired.
static void *fx_wait_claim(FxWait *w) {
    void *handle = w->handle;
    w->handle = NULL;
    return handle;
}

static void fx_wait_finish(FxWait *w) {
    atomic_store_explicit(&w->done, true, memory_order_release);
    fx_wait_release(w);
}

static void on_fx_adapter(WGPURequestAdapterStatus status, WGPUAdapter adapter, WGPUStringView msg, void *u1, void *u2) {
    (void)msg;
    (void)u2;
    FxWait *w = (FxWait *)u1;
    if (!w) {
        if (adapter) wgpuAdapterRelease(adapter);
        return;
    }
    if (status == WGPURequestAdapterStatus_Success) {
        w->handle = adapter;
    } else if (adapter) {
        wgpuAdapterRelease(adapter);
    }
    fx_wait_finish(w);
}

static void on_fx_device(WGPURequestDeviceStatus status, WGPUDevice device, WGPUStringView msg, void *u1, void *u2) {
    (void)msg;
    (void)u2;
    FxWait *w = (FxWait *)u1;
    if (!w) {
        if (device) wgpuDeviceRelease(device);
        return;
    }
    if (status == WGPURequestDeviceStatus_Success) {
        w->handle = device;
    } else if (device) {
        wgpuDeviceRelease(device);
    }
    fx_wait_finish(w);
}

static void on_fx_map(WGPUMapAsyncStatus status, WGPUStringView msg, void *u1, void *u2) {
    (void)msg;
    (void)u2;
    FxWait *w = (FxWait *)u1;
    if (!w) return;
    w->map_status = status;
    fx_wait_finish(w);
}

// Error scopes, adapted from pinned stock wgpu_linux.c: wgpu-native
// answers each pop before it returns, so *failed (caller stack) is
// safe as userdata1. A scope error whose message reports device loss
// also latches the shared failed state, since scope errors can carry
// a loss that deviceLostCallbackInfo never fires for.
static bool fx_msg_is_device_lost(WGPUStringView msg) {
    static const char needle[] = "device is lost";
    const size_t nlen = sizeof(needle) - 1u;
    if (!msg.data || msg.length < nlen) return false;
    for (size_t i = 0; i + nlen <= msg.length; i++) {
        size_t j = 0;
        for (; j < nlen; j++) {
            char c = msg.data[i + j];
            if (c >= 'A' && c <= 'Z') c = (char)(c + ('a' - 'A'));
            if (c != needle[j]) break;
        }
        if (j == nlen) return true;
    }
    return false;
}

static void on_fx_pop_scope(WGPUPopErrorScopeStatus status, WGPUErrorType type, WGPUStringView msg, void *u1, void *u2) {
    if (status != WGPUPopErrorScopeStatus_Success || type != WGPUErrorType_NoError) {
        *(bool *)u1 = true;
        Fx *fx = (Fx *)u2;
        if (fx && fx->state && fx_msg_is_device_lost(msg)) {
            atomic_store_explicit(&fx->state->failed, true, memory_order_release);
        }
    }
}

static void fx_push_scopes(Fx *fx) {
    wgpuDevicePushErrorScope(fx->device, WGPUErrorFilter_Validation);
    wgpuDevicePushErrorScope(fx->device, WGPUErrorFilter_OutOfMemory);
}

// Sets *failed if anything since fx_push_scopes failed.
static void fx_pop_scopes(Fx *fx, bool *failed) {
    *failed = false;
    WGPUPopErrorScopeCallbackInfo pop = WGPU_POP_ERROR_SCOPE_CALLBACK_INFO_INIT;
    pop.mode = WGPUCallbackMode_AllowSpontaneous;
    pop.callback = on_fx_pop_scope;
    pop.userdata1 = failed;
    pop.userdata2 = fx;
    wgpuDevicePopErrorScope(fx->device, pop);
    wgpuDevicePopErrorScope(fx->device, pop);
    if (fx_dead(fx)) *failed = true;
}

// wgpu returns a non-null invalid encoder handle on OOM or device loss,
// and finishing one aborts: check its error scopes before recording,
// and drop the whole context on failure (no stale success later).
static WGPUCommandEncoder fx_create_encoder_checked(Fx *fx) {
    if (!fx->device || fx_dead(fx)) return NULL;
    bool failed = false;
    fx_push_scopes(fx);
    WGPUCommandEncoder enc = wgpuDeviceCreateCommandEncoder(fx->device, NULL);
    fx_pop_scopes(fx, &failed);
    if (!failed && enc && !fx_dead(fx)) return enc;
    if (enc) wgpuCommandEncoderRelease(enc);
    fx->failed = true;
    return NULL;
}

static Fx *fx_from_handle(uint64_t handle) {
    if (handle == 0u) return NULL;
    uintptr_t p = (uintptr_t)handle;
    if ((p & (uintptr_t)7u) != 0u) return NULL;
    return (Fx *)p;
}

static void fx_destroy(Fx *fx) {
    if (!fx) return;
    // No drain wait on this path (quit must not stall): wgpu keeps a
    // submitted frame's resources alive until its work finishes, so
    // releasing the handles here is safe without polling first.
    if (fx->readback_buffer) wgpuBufferRelease(fx->readback_buffer);
    if (fx->target_view) wgpuTextureViewRelease(fx->target_view);
    if (fx->target_texture) wgpuTextureRelease(fx->target_texture);
    if (fx->bind_group) wgpuBindGroupRelease(fx->bind_group);
    if (fx->pipeline) wgpuRenderPipelineRelease(fx->pipeline);
    if (fx->pipeline_layout) wgpuPipelineLayoutRelease(fx->pipeline_layout);
    if (fx->bind_group_layout) wgpuBindGroupLayoutRelease(fx->bind_group_layout);
    if (fx->uniform_buffer) wgpuBufferRelease(fx->uniform_buffer);
    if (fx->queue) wgpuQueueRelease(fx->queue);
    if (fx->device) wgpuDeviceRelease(fx->device);
    if (fx->adapter) wgpuAdapterRelease(fx->adapter);
    fx_state_release(fx->state);
    fx->state = NULL;
    if (fx->instance) wgpuInstanceRelease(fx->instance);
    free(fx);
}

uint64_t sigil_fx_create(const uint8_t *source, size_t source_len, uint64_t width, uint64_t height) {
    if (!source || source_len < 1u || source_len > (size_t)FX_SOURCE_MAX) return 0u;
    if (width < 1u || width > (uint64_t)FX_DIM_MAX) return 0u;
    if (height < 1u || height > (uint64_t)FX_DIM_MAX) return 0u;
    if (width * height > (uint64_t)FX_PIXELS_MAX) return 0u;

    Fx *fx = calloc(1, sizeof(*fx));
    if (!fx) return 0u;
    fx->width = (uint32_t)width;
    fx->height = (uint32_t)height;
    fx->bytes_per_row = (uint32_t)((width * 4u + 255u) / 256u * 256u);
    fx->staging_bytes = (uint64_t)fx->bytes_per_row * height;

    WGPUInstanceDescriptor idesc = WGPU_INSTANCE_DESCRIPTOR_INIT;
    fx->instance = wgpuCreateInstance(&idesc);
    if (!fx->instance) {
        free(fx);
        return 0u;
    }

    // Probe for a Vulkan adapter before requesting one: with no Vulkan
    // backend present, requesting can abort inside wgpu-native instead
    // of reporting through the callback. No adapter, no renderer.
    WGPUInstanceEnumerateAdapterOptions enumerate_options = {
        .nextInChain = NULL,
        .backends = WGPUInstanceBackend_Vulkan,
    };
    if (wgpuInstanceEnumerateAdapters(fx->instance, &enumerate_options, NULL) == 0u) {
        fx_destroy(fx);
        return 0u;
    }

    WGPURequestAdapterOptions aopts = WGPU_REQUEST_ADAPTER_OPTIONS_INIT;
    aopts.backendType = WGPUBackendType_Vulkan;
    FxWait *aw = fx_wait_new(FXW_ADAPTER, fx->instance, NULL);
    if (!aw) {
        fx_destroy(fx);
        return 0u;
    }
    WGPURequestAdapterCallbackInfo aci = WGPU_REQUEST_ADAPTER_CALLBACK_INFO_INIT;
    aci.mode = WGPUCallbackMode_AllowSpontaneous;
    aci.callback = on_fx_adapter;
    aci.userdata1 = aw;
    wgpuInstanceRequestAdapter(fx->instance, &aopts, aci);
    if (fx_wait_done(fx->instance, NULL, &aw->done, FX_ADAPTER_WAIT_MS) &&
        atomic_load_explicit(&aw->done, memory_order_acquire)) {
        fx->adapter = (WGPUAdapter)fx_wait_claim(aw);
    }
    fx_wait_release(aw);
    if (!fx->adapter) {
        fx_destroy(fx);
        return 0u;
    }

    WGPULimits limits = WGPU_LIMITS_INIT;
    uint32_t max_dim = fx->width > fx->height ? fx->width : fx->height;
    if (wgpuAdapterGetLimits(fx->adapter, &limits) != WGPUStatus_Success ||
        limits.maxTextureDimension2D < max_dim) {
        fx_destroy(fx);
        return 0u;
    }

    fx->state = calloc(1, sizeof(*fx->state));
    if (!fx->state) {
        fx_destroy(fx);
        return 0u;
    }
    atomic_init(&fx->state->refs, 1u);
    atomic_init(&fx->state->failed, false);

    FxWait *dw = fx_wait_new(FXW_DEVICE, fx->instance, fx->state);
    if (!dw) {
        fx_destroy(fx);
        return 0u;
    }
    WGPUDeviceDescriptor ddesc = WGPU_DEVICE_DESCRIPTOR_INIT;
    ddesc.deviceLostCallbackInfo.mode = WGPUCallbackMode_AllowSpontaneous;
    ddesc.deviceLostCallbackInfo.callback = on_fx_device_lost;
    ddesc.deviceLostCallbackInfo.userdata1 = fx->state;
    ddesc.uncapturedErrorCallbackInfo.callback = on_fx_error;
    ddesc.uncapturedErrorCallbackInfo.userdata1 = fx->state;
    WGPURequestDeviceCallbackInfo dci = WGPU_REQUEST_DEVICE_CALLBACK_INFO_INIT;
    dci.mode = WGPUCallbackMode_AllowSpontaneous;
    dci.callback = on_fx_device;
    dci.userdata1 = dw;
    wgpuAdapterRequestDevice(fx->adapter, &ddesc, dci);
    if (fx_wait_done(fx->instance, NULL, &dw->done, FX_DEVICE_WAIT_MS) &&
        atomic_load_explicit(&dw->done, memory_order_acquire)) {
        fx->device = (WGPUDevice)fx_wait_claim(dw);
    }
    fx_wait_release(dw);
    if (!fx->device || fx_dead(fx)) {
        fx_destroy(fx);
        return 0u;
    }
    fx->queue = wgpuDeviceGetQueue(fx->device);
    if (!fx->queue) {
        fx_destroy(fx);
        return 0u;
    }

    bool failed = false;
    fx_push_scopes(fx);

    WGPUShaderSourceWGSL wgsl = WGPU_SHADER_SOURCE_WGSL_INIT;
    wgsl.code.data = (const char *)source;
    wgsl.code.length = source_len;
    WGPUShaderModuleDescriptor smd = WGPU_SHADER_MODULE_DESCRIPTOR_INIT;
    smd.nextInChain = &wgsl.chain;
    WGPUShaderModule shader = wgpuDeviceCreateShaderModule(fx->device, &smd);

    WGPUBindGroupLayoutEntry entry = { 0 };
    entry.binding = 0;
    entry.visibility = WGPUShaderStage_Fragment;
    entry.buffer.type = WGPUBufferBindingType_Uniform;
    entry.buffer.minBindingSize = sizeof(FxUniforms);
    WGPUBindGroupLayoutDescriptor bgl_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    bgl_desc.entryCount = 1;
    bgl_desc.entries = &entry;
    fx->bind_group_layout = wgpuDeviceCreateBindGroupLayout(fx->device, &bgl_desc);

    WGPUPipelineLayoutDescriptor pl_desc = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl_desc.bindGroupLayoutCount = 1;
    pl_desc.bindGroupLayouts = &fx->bind_group_layout;
    fx->pipeline_layout = wgpuDeviceCreatePipelineLayout(fx->device, &pl_desc);

    WGPUBufferDescriptor ubd = WGPU_BUFFER_DESCRIPTOR_INIT;
    ubd.usage = WGPUBufferUsage_Uniform | WGPUBufferUsage_CopyDst;
    ubd.size = sizeof(FxUniforms);
    fx->uniform_buffer = wgpuDeviceCreateBuffer(fx->device, &ubd);

    if (shader && fx->pipeline_layout && fx->uniform_buffer) {
        WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
        target.format = WGPUTextureFormat_RGBA8Unorm;
        target.blend = NULL;
        target.writeMask = WGPUColorWriteMask_All;
        WGPUFragmentState frag = WGPU_FRAGMENT_STATE_INIT;
        frag.module = shader;
        frag.entryPoint.data = "fs_main";
        frag.entryPoint.length = 7u;
        frag.targetCount = 1;
        frag.targets = &target;
        WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
        desc.layout = fx->pipeline_layout;
        desc.vertex.module = shader;
        desc.vertex.entryPoint.data = "vs_main";
        desc.vertex.entryPoint.length = 7u;
        desc.primitive.topology = WGPUPrimitiveTopology_TriangleList;
        desc.primitive.cullMode = WGPUCullMode_None;
        desc.multisample.count = 1;
        desc.multisample.mask = 0xFFFFFFFFu;
        desc.fragment = &frag;
        fx->pipeline = wgpuDeviceCreateRenderPipeline(fx->device, &desc);
    }

    if (fx->bind_group_layout && fx->uniform_buffer) {
        WGPUBindGroupEntry bg_entry = { 0 };
        bg_entry.binding = 0;
        bg_entry.buffer = fx->uniform_buffer;
        bg_entry.offset = 0;
        bg_entry.size = sizeof(FxUniforms);
        WGPUBindGroupDescriptor bg_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
        bg_desc.layout = fx->bind_group_layout;
        bg_desc.entryCount = 1;
        bg_desc.entries = &bg_entry;
        fx->bind_group = wgpuDeviceCreateBindGroup(fx->device, &bg_desc);
    }

    WGPUTextureDescriptor td = WGPU_TEXTURE_DESCRIPTOR_INIT;
    td.usage = WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_CopySrc;
    td.dimension = WGPUTextureDimension_2D;
    td.size.width = fx->width;
    td.size.height = fx->height;
    td.size.depthOrArrayLayers = 1;
    td.format = WGPUTextureFormat_RGBA8Unorm;
    td.mipLevelCount = 1;
    td.sampleCount = 1;
    fx->target_texture = wgpuDeviceCreateTexture(fx->device, &td);
    fx->target_view = fx->target_texture ? wgpuTextureCreateView(fx->target_texture, NULL) : NULL;

    WGPUBufferDescriptor rbd = WGPU_BUFFER_DESCRIPTOR_INIT;
    rbd.usage = WGPUBufferUsage_CopyDst | WGPUBufferUsage_MapRead;
    rbd.size = fx->staging_bytes;
    fx->readback_buffer = wgpuDeviceCreateBuffer(fx->device, &rbd);

    fx_pop_scopes(fx, &failed);
    // The one pipeline retains the shader module internally, so the
    // module handle ends here on both paths; on failure fx_destroy
    // releases whatever else was made.
    if (shader) wgpuShaderModuleRelease(shader);
    if (failed || !fx->pipeline_layout || !fx->uniform_buffer || !fx->pipeline ||
        !fx->bind_group || !fx->target_view || !fx->readback_buffer) {
        fx_destroy(fx);
        return 0u;
    }

    uint64_t handle = (uint64_t)(uintptr_t)fx;
    return handle != 0u ? handle : 0u;
}

bool sigil_fx_render(uint64_t handle, uint64_t elapsed_ms, uint8_t *out, size_t out_len) {
    Fx *fx = fx_from_handle(handle);
    if (!fx || !out || fx_dead(fx)) return false;
    uint64_t tight_row = (uint64_t)fx->width * 4u;
    if ((uint64_t)out_len != tight_row * (uint64_t)fx->height) return false;

    FxUniforms uniforms = { 0 };
    uniforms.pixel_size[0] = (float)fx->width;
    uniforms.pixel_size[1] = (float)fx->height;
    uniforms.layer_size[0] = (float)fx->width;
    uniforms.layer_size[1] = (float)fx->height;
    uniforms.elapsed = (float)((double)elapsed_ms / 1000.0);
    wgpuQueueWriteBuffer(fx->queue, fx->uniform_buffer, 0, &uniforms, sizeof(uniforms));
    if (fx_dead(fx)) return false;

    WGPUCommandEncoder encoder = fx_create_encoder_checked(fx);
    if (!encoder) return false; // context already dropped there

    bool failed = false;
    WGPUCommandBuffer command_buffer = NULL;
    fx_push_scopes(fx);
    WGPURenderPassColorAttachment attachment = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
    attachment.view = fx->target_view;
    attachment.loadOp = WGPULoadOp_Clear;
    attachment.storeOp = WGPUStoreOp_Store;
    WGPURenderPassDescriptor pass_desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
    pass_desc.colorAttachmentCount = 1;
    pass_desc.colorAttachments = &attachment;
    WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &pass_desc);
    if (pass) {
        wgpuRenderPassEncoderSetPipeline(pass, fx->pipeline);
        wgpuRenderPassEncoderSetBindGroup(pass, 0, fx->bind_group, 0, NULL);
        wgpuRenderPassEncoderDraw(pass, 3u, 1u, 0u, 0u);
        wgpuRenderPassEncoderEnd(pass);
        wgpuRenderPassEncoderRelease(pass);
        WGPUTexelCopyTextureInfo src = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
        src.texture = fx->target_texture;
        src.aspect = WGPUTextureAspect_All;
        WGPUTexelCopyBufferInfo dst = WGPU_TEXEL_COPY_BUFFER_INFO_INIT;
        dst.buffer = fx->readback_buffer;
        dst.layout.bytesPerRow = fx->bytes_per_row;
        dst.layout.rowsPerImage = fx->height;
        WGPUExtent3D extent = { fx->width, fx->height, 1 };
        wgpuCommandEncoderCopyTextureToBuffer(encoder, &src, &dst, &extent);
        // Finish only a pass that recorded; an invalid encoder's
        // finish aborts inside wgpu-native (stock wgpu_linux.c).
        if (!fx_dead(fx)) command_buffer = wgpuCommandEncoderFinish(encoder, NULL);
    }
    wgpuCommandEncoderRelease(encoder);
    fx_pop_scopes(fx, &failed);
    if (failed || !command_buffer) {
        if (command_buffer) wgpuCommandBufferRelease(command_buffer);
        fx->failed = true;
        return false;
    }
    wgpuQueueSubmit(fx->queue, 1, &command_buffer);
    wgpuCommandBufferRelease(command_buffer);
    if (fx_dead(fx)) return false;

    FxWait *mw = fx_wait_new(FXW_MAP, fx->instance, fx->state);
    if (!mw) {
        fx->failed = true;
        return false;
    }
    mw->handle = fx->readback_buffer;
    WGPUBufferMapCallbackInfo mci = WGPU_BUFFER_MAP_CALLBACK_INFO_INIT;
    mci.mode = WGPUCallbackMode_AllowSpontaneous;
    mci.callback = on_fx_map;
    mci.userdata1 = mw;
    wgpuBufferMapAsync(fx->readback_buffer, WGPUMapMode_Read, 0, (size_t)fx->staging_bytes, mci);
    bool map_done = fx_wait_done(fx->instance, fx->device, &mw->done, FX_MAP_WAIT_MS);
    bool map_ok = false;
    if (map_done && atomic_load_explicit(&mw->done, memory_order_acquire)) {
        map_ok = mw->map_status == WGPUMapAsyncStatus_Success;
        fx_wait_claim(mw);
    }
    fx_wait_release(mw);
    if (!map_done) {
        // Timed out: the wait state owns the buffer and the late
        // callback unmaps/releases it. The context is dropped for
        // good — later renders refuse instead of recreating anything.
        fx->readback_buffer = NULL;
        fx->failed = true;
        return false;
    }
    if (!map_ok || fx_dead(fx)) {
        if (fx->readback_buffer) wgpuBufferRelease(fx->readback_buffer);
        fx->readback_buffer = NULL;
        fx->failed = true;
        return false;
    }

    const uint8_t *mapped = wgpuBufferGetConstMappedRange(fx->readback_buffer, 0, (size_t)fx->staging_bytes);
    if (!mapped) {
        wgpuBufferUnmap(fx->readback_buffer);
        fx->failed = true;
        return false;
    }
    if ((uint64_t)fx->bytes_per_row == tight_row) {
        memcpy(out, mapped, (size_t)((uint64_t)out_len));
    } else {
        for (uint32_t y = 0; y < fx->height; y++) {
            memcpy(out + (size_t)y * (size_t)tight_row,
                   mapped + (size_t)y * fx->bytes_per_row,
                   (size_t)tight_row);
        }
    }
    wgpuBufferUnmap(fx->readback_buffer);
    return !fx_dead(fx);
}

void sigil_fx_release(uint64_t handle) {
    Fx *fx = fx_from_handle(handle);
    if (fx) fx_destroy(fx);
}

#endif
