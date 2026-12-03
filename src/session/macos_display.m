#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <dispatch/dispatch.h>
#include <stdint.h>
#include <unistd.h>

// Only method signatures needed by the runtime bridge are declared here.
// The classes are resolved at runtime because CoreGraphics does not publish them.
@protocol VddDisplayDescriptor <NSObject>
@property(nonatomic) uint32_t vendorID;
@property(nonatomic) uint32_t productID;
@property(nonatomic) uint32_t serialNum;
@property(nonatomic) uint32_t serialNumber;
@property(nonatomic, strong) NSString *name;
@property(nonatomic, strong) dispatch_queue_t queue;
@property(nonatomic) uint32_t maxPixelsWide;
@property(nonatomic) uint32_t maxPixelsHigh;
@property(nonatomic) CGSize sizeInMillimeters;
@property(nonatomic) CGPoint redPrimary;
@property(nonatomic) CGPoint greenPrimary;
@property(nonatomic) CGPoint bluePrimary;
@property(nonatomic) CGPoint whitePoint;
@end

@protocol VddDisplaySettings <NSObject>
@property(nonatomic, strong) NSArray *modes;
@end

@protocol VddDisplayMode <NSObject>
- (instancetype)initWithWidth:(uint32_t)width height:(uint32_t)height refreshRate:(double)refreshRate;
@end

@protocol VddDisplay <NSObject>
@property(nonatomic, readonly) CGDirectDisplayID displayID;
- (instancetype)initWithDescriptor:(id<VddDisplayDescriptor>)descriptor;
- (BOOL)applySettings:(id<VddDisplaySettings>)settings;
@end

typedef struct {
    uint32_t id;
    uint32_t vendor;
    uint32_t model;
    uint32_t serial;
    uint32_t active;
    uint32_t asleep;
} VddOutput;

static const uint32_t vendor_id = 0x5644;
static const uint32_t product_id = 0x4453;
static id<VddDisplay> owned_display;

static uint32_t serial_number(void) {
    return 0x56444400 ^ (uint32_t)getuid();
}

uint32_t vdd_mac_owned_id(void) {
    return owned_display.displayID;
}

uint32_t vdd_mac_matches_identity(uint32_t vendor, uint32_t model, uint32_t serial) {
    return vendor == vendor_id && model == product_id && serial == serial_number();
}

int32_t vdd_mac_outputs(VddOutput *outputs, uint32_t capacity, uint32_t *count) {
    CGDirectDisplayID ids[64];
    if (capacity > 64) {
        return kCGErrorIllegalArgument;
    }
    CGError result = CGGetOnlineDisplayList(capacity, ids, count);
    if (result != kCGErrorSuccess) {
        return result;
    }
    if (*count >= capacity) {
        return kCGErrorRangeCheck;
    }
    for (uint32_t i = 0; i < *count; ++i) {
        CGDirectDisplayID id = ids[i];
        outputs[i] = (VddOutput) {
            id, CGDisplayVendorNumber(id), CGDisplayModelNumber(id), CGDisplaySerialNumber(id),
            CGDisplayIsActive(id), CGDisplayIsAsleep(id)
        };
    }
    return kCGErrorSuccess;
}

int32_t vdd_mac_set_enabled(uint32_t enabled) {
    @autoreleasepool {
        if (!enabled) {
            owned_display = nil;
            return 0;
        }
        if (owned_display && CGDisplayIsOnline(owned_display.displayID)) {
            return 0;
        }
        owned_display = nil;
        Class descriptorClass = NSClassFromString(@"CGVirtualDisplayDescriptor");
        Class displayClass = NSClassFromString(@"CGVirtualDisplay");
        Class settingsClass = NSClassFromString(@"CGVirtualDisplaySettings");
        Class modeClass = NSClassFromString(@"CGVirtualDisplayMode");
        if (!descriptorClass || !displayClass || !settingsClass || !modeClass) {
            return 1;
        }
        @try {
            id<VddDisplayDescriptor> descriptor = [descriptorClass new];
            descriptor.name = @"VddSwitch";
            descriptor.queue = dispatch_get_global_queue(DISPATCH_QUEUE_PRIORITY_DEFAULT, 0);
            descriptor.vendorID = vendor_id;
            descriptor.productID = product_id;
            descriptor.serialNum = serial_number();
            if ([descriptor respondsToSelector:@selector(setSerialNumber:)]) {
                descriptor.serialNumber = serial_number();
            }
            descriptor.maxPixelsWide = 1920;
            descriptor.maxPixelsHigh = 1080;
            descriptor.sizeInMillimeters = CGSizeMake(508, 286);
            descriptor.redPrimary = CGPointMake(0.64, 0.33);
            descriptor.greenPrimary = CGPointMake(0.30, 0.60);
            descriptor.bluePrimary = CGPointMake(0.15, 0.06);
            descriptor.whitePoint = CGPointMake(0.3127, 0.3290);

            id<VddDisplay> display = [(id<VddDisplay>)[displayClass alloc] initWithDescriptor:descriptor];
            id<VddDisplayMode> mode = [(id<VddDisplayMode>)[modeClass alloc]
                initWithWidth:1920 height:1080 refreshRate:60.0];
            id<VddDisplaySettings> settings = [settingsClass new];
            if (!display || !mode || !settings) {
                return 2;
            }
            settings.modes = @[mode];
            if (![display applySettings:settings] || !display.displayID) {
                return 3;
            }
            owned_display = display;
            return 0;
        } @catch (NSException *exception) {
            (void)exception;
            return 4;
        }
    }
}

void vdd_mac_pump(double seconds) {
    @autoreleasepool {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, false);
    }
}
