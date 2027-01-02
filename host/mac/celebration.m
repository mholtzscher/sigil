// macOS celebration shaders: one MSL source compiled to an
// offscreen Metal pipeline, rendered to straight-alpha RGBA8.
// Headless (no view/drawable); one linear owner on the serial
// Blood worker, so calls for a handle never overlap.
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <dispatch/dispatch.h>
#include <stdbool.h>
#include <stdint.h>

#define SIGIL_FX_SOURCE_MAX 65536ULL
#define SIGIL_FX_DIM_MAX 4096ULL
#define SIGIL_FX_PIXELS_MAX 8294400ULL
#define SIGIL_FX_WAIT_NS NSEC_PER_SEC

typedef struct {
    float pixel_size[2];
    float layer_offset[2];
    float layer_size[2];
    float elapsed;
    float pad;
} SigilFxUniforms;

_Static_assert(sizeof(SigilFxUniforms) == 32, "celebration uniforms must be 32 bytes");

@interface SigilFxContext : NSObject
@property(nonatomic, strong) id<MTLCommandQueue> queue;
@property(nonatomic, strong) id<MTLRenderPipelineState> pipeline;
@property(nonatomic, strong) id<MTLTexture> texture;
@property(nonatomic, assign) BOOL poisoned;
@end

@implementation SigilFxContext
@end

uint64_t sigil_fx_create(const uint8_t *source, size_t source_len, uint64_t width, uint64_t height) {
    // Dimensions are checked before the product, so it cannot overflow.
    if (!source || source_len < 1 || source_len > SIGIL_FX_SOURCE_MAX || width < 1 ||
        width > SIGIL_FX_DIM_MAX || height < 1 || height > SIGIL_FX_DIM_MAX ||
        width * height > SIGIL_FX_PIXELS_MAX) {
        return 0;
    }
    @autoreleasepool {
        NSString *text = [[NSString alloc] initWithBytes:source length:source_len encoding:NSUTF8StringEncoding];
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (!text || !device) return 0;
        NSError *error = nil;
        id<MTLLibrary> library = [device newLibraryWithSource:text options:nil error:&error];
        id<MTLFunction> vertex = library ? [library newFunctionWithName:@"vs_main"] : nil;
        id<MTLFunction> fragment = library ? [library newFunctionWithName:@"fs_main"] : nil;
        if (!vertex || !fragment) return 0;
        MTLRenderPipelineDescriptor *descriptor = [[MTLRenderPipelineDescriptor alloc] init];
        descriptor.vertexFunction = vertex;
        descriptor.fragmentFunction = fragment;
        descriptor.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
        descriptor.colorAttachments[0].blendingEnabled = NO; // straight alpha
        id<MTLRenderPipelineState> pipeline = [device newRenderPipelineStateWithDescriptor:descriptor error:&error];
        MTLTextureDescriptor *texdesc = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                                                           width:width
                                                                                          height:height
                                                                                       mipmapped:NO];
        texdesc.usage = MTLTextureUsageRenderTarget;
        texdesc.storageMode = MTLStorageModeShared;
        id<MTLTexture> texture = [device newTextureWithDescriptor:texdesc];
        id<MTLCommandQueue> queue = [device newCommandQueue];
        if (!pipeline || !texture || !queue) return 0;
        SigilFxContext *context = [[SigilFxContext alloc] init];
        context.queue = queue;
        context.pipeline = pipeline;
        context.texture = texture;
        return (uint64_t)(uintptr_t)CFBridgingRetain(context);
    }
}

bool sigil_fx_render(uint64_t handle, uint64_t elapsed_ms, uint8_t *out, size_t out_len) {
    if (!handle || !out) return false;
    @autoreleasepool {
        SigilFxContext *context = (__bridge SigilFxContext *)(void *)(uintptr_t)handle;
        NSUInteger width = context.texture.width;
        NSUInteger height = context.texture.height;
        if (context.poisoned || (uint64_t)out_len != (uint64_t)width * height * 4) return false;
        SigilFxUniforms uniforms = {
            .pixel_size = {(float)width, (float)height},
            .layer_offset = {0.0f, 0.0f},
            .layer_size = {(float)width, (float)height},
            .elapsed = (float)((double)elapsed_ms / 1000.0),
            .pad = 0.0f,
        };
        id<MTLCommandBuffer> command = [context.queue commandBuffer];
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = context.texture;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0.0, 0.0, 0.0, 0.0);
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLRenderCommandEncoder> encoder = [command renderCommandEncoderWithDescriptor:pass];
        if (!encoder) return false;
        [encoder setRenderPipelineState:context.pipeline];
        [encoder setVertexBytes:&uniforms length:sizeof(uniforms) atIndex:0];
        [encoder setFragmentBytes:&uniforms length:sizeof(uniforms) atIndex:0];
        [encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
        [encoder endEncoding];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [command addCompletedHandler:^(id<MTLCommandBuffer> finished) {
            (void)finished;
            dispatch_semaphore_signal(done);
        }];
        [command commit];
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, SIGIL_FX_WAIT_NS)) != 0) {
            // Still in flight; the command buffer retains the
            // texture/pipeline, but this handle must never reuse
            // the texture, so poison it.
            context.poisoned = YES;
            return false;
        }
        if (command.status != MTLCommandBufferStatusCompleted) return false;
        [context.texture getBytes:out bytesPerRow:width * 4 fromRegion:MTLRegionMake2D(0, 0, width, height) mipmapLevel:0];
        return true;
    }
}

void sigil_fx_release(uint64_t handle) {
    if (handle) CFBridgingRelease((void *)(uintptr_t)handle);
}
