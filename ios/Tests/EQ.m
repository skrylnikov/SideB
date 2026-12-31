#import "../SideB/AudioFilter.h"
#include <math.h>

// Measure the real AVFoundation tap against a mono 910 Hz calibration tone.
static double rms(AVAsset *asset, AVAssetTrack *track, uint64_t settings) {
    SBSetBands(settings);
    AVPlayerItem *item = [AVPlayerItem playerItemWithAsset:asset];
    if (!SBInstallFilter(item,track.trackID)) abort();
    NSError *error = nil;
    AVAssetReader *reader = [AVAssetReader assetReaderWithAsset:asset error:&error];
    NSDictionary *pcm = @{AVFormatIDKey:@(kAudioFormatLinearPCM), AVLinearPCMBitDepthKey:@32,
                          AVLinearPCMIsFloatKey:@YES,AVLinearPCMIsNonInterleaved:@NO};
    AVAssetReaderAudioMixOutput *output = [AVAssetReaderAudioMixOutput assetReaderAudioMixOutputWithAudioTracks:@[track] audioSettings:pcm];
    output.audioMix = item.audioMix;
    [reader addOutput:output];
    if (![reader startReading]) abort();
    CMSampleBufferRef sample;
    double sum = 0;
    size_t count = 0;
    while ((sample = [output copyNextSampleBuffer])) {
        CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sample);
        size_t bytes = CMBlockBufferGetDataLength(block);
        float *data = malloc(bytes);
        if (CMBlockBufferCopyDataBytes(block,0,bytes,data)) abort();
        for(size_t n=0;n<bytes/sizeof(float);n++) { sum += data[n]*data[n]; count++; }
        free(data);
        CFRelease(sample);
    }
    if (count < 40000 || reader.error) abort();
    return sqrt(sum/count);
}
int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc != 2) return 2;
        AVAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:@(argv[1])] options:nil];
        AVAssetTrack *track = [asset tracksWithMediaType:AVMediaTypeAudio].firstObject;
        double dry = rms(asset,track,0);
        double cut = rms(asset,track,(uint64_t)(uint8_t)-6 << 16);
        double other = rms(asset,track,(uint8_t)-6);
        double db = 20*log10(cut/dry);
        printf("910 Hz cut: %.3f dB; 60 Hz cut at 910 Hz: %.3f dB\n",db,20*log10(other/dry));
        return !(fabs(db+6)<0.15 && fabs(other/dry-1)<0.02);
    }
}
