#import "AudioFilter.h"
#import <MediaToolbox/MediaToolbox.h>
#include <stdatomic.h>
#include <math.h>

// One settings snapshot shared by both players during crossfades. The render
// callback owns its delay lines and never allocates, locks or calls Swift.
static _Atomic(uint64_t) settings;
void SBSetBands(uint64_t packed) { atomic_store(&settings, packed); }

typedef struct { double b0, b1, b2, a1, a2; } Band;
typedef struct { double s1, s2; } SBDelay;
typedef struct {
    double rate, scale, wet;
    uint64_t applied;
    Band bands[5];
    SBDelay history[8][5];
} Filter;

static void configure(Filter *f, uint64_t packed) {
    const double center[] = {60, 230, 910, 3600, 12000};
    double boost = 0;
    for (int i=0; i<5; i++) {
        int db = (int8_t)(packed >> (8*i));
        boost = fmax(boost, db);
        double w = 2*M_PI*fmin(center[i], f->rate*0.43)/f->rate;
        double a = pow(10, db/40.0), alpha = sin(w)/(2*0.85);
        double d = 1 + alpha/a, middle = -2*cos(w)/d;
        f->bands[i] = (Band){(1+alpha*a)/d, middle, (1-alpha*a)/d, middle, (1-alpha/a)/d};
    }
    f->scale = pow(10, -boost/20);
    f->applied = packed;
}

static void prepare(MTAudioProcessingTapRef tap, CMItemCount maxFrames,
                    const AudioStreamBasicDescription *format) {
    Filter *f = MTAudioProcessingTapGetStorage(tap);
    memset(f,0,sizeof(*f));
    if (format->mFormatID != kAudioFormatLinearPCM ||
        !(format->mFormatFlags & kAudioFormatFlagIsFloat) || format->mBitsPerChannel != 32 ||
        format->mChannelsPerFrame > 8 || format->mSampleRate <= 0) return;
    f->rate = format->mSampleRate;
    configure(f, atomic_load(&settings));
    f->wet = f->applied != 0;
}

static void initialize(MTAudioProcessingTapRef tap, void *client, void **out) { *out = client; }
static void finalize(MTAudioProcessingTapRef tap) { free(MTAudioProcessingTapGetStorage(tap)); }

static void render(MTAudioProcessingTapRef tap, CMItemCount frames, MTAudioProcessingTapFlags flags,
                   AudioBufferList *buffers, CMItemCount *count, MTAudioProcessingTapFlags *outFlags) {
    if (MTAudioProcessingTapGetSourceAudio(tap,frames,buffers,outFlags,NULL,count) != noErr) {
        *count = 0;
        return;
    }
    Filter *f = MTAudioProcessingTapGetStorage(tap);
    if (!f->rate) return;
    uint64_t packed = atomic_load(&settings);
    if (packed && packed != f->applied) configure(f, packed);
    if (!packed && f->wet == 0) return;
    if (*outFlags & kMTAudioProcessingTapFlag_StartOfStream) memset(f->history,0,sizeof(f->history));
    unsigned channel = 0;
    double step = (packed ? 1 : -1)/(0.015*f->rate);
    for (unsigned b=0;b<buffers->mNumberBuffers;b++) {
        AudioBuffer buffer = buffers->mBuffers[b];
        float *samples = buffer.mData;
        if (!samples || buffer.mDataByteSize < *count * buffer.mNumberChannels * sizeof(float)) return;
        for (unsigned c=0;c<buffer.mNumberChannels && channel<8;c++,channel++) {
            double wet = f->wet;
            for (CMItemCount n=0;n<*count;n++) {
                float *sample = samples + n*buffer.mNumberChannels+c;
                double x = *sample * f->scale;
                for (int i=0;i<5;i++) {
                    const Band *k = &f->bands[i];
                    SBDelay *z = &f->history[channel][i];
                    double y = x*k->b0+z->s1;
                    z->s1 = x*k->b1-y*k->a1+z->s2;
                    z->s2 = x*k->b2-y*k->a2;
                    x = y;
                }
                wet = fmin(1,fmax(0,wet+step));
                *sample = (float)(*sample + wet*(fmin(1,fmax(-1,x)) - *sample));
            }
        }
    }
    f->wet = fmin(1,fmax(0,f->wet+step*(*count)));
    if (!packed && !f->wet) memset(f->history,0,sizeof(f->history));
}

BOOL SBInstallFilter(AVPlayerItem *item, CMPersistentTrackID trackID) {
    Filter *state = calloc(1,sizeof(Filter));
    if (!state) return NO;
    MTAudioProcessingTapCallbacks callbacks = {kMTAudioProcessingTapCallbacksVersion_0,
        state, initialize, finalize, prepare, NULL, render};
    MTAudioProcessingTapRef tap = NULL;
    if (MTAudioProcessingTapCreate(NULL,&callbacks,kMTAudioProcessingTapCreationFlag_PreEffects,&tap)) {
        free(state);
        return NO;
    }
    AVMutableAudioMixInputParameters *input = [AVMutableAudioMixInputParameters audioMixInputParameters];
    input.trackID = trackID;
    input.audioTapProcessor = tap;
    CFRelease(tap);
    AVMutableAudioMix *mix = [AVMutableAudioMix audioMix];
    mix.inputParameters = @[input];
    item.audioMix = mix;
    return YES;
}
