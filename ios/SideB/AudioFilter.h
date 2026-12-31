#import <AVFoundation/AVFoundation.h>

void SBSetBands(uint64_t packed);
BOOL SBInstallFilter(AVPlayerItem * _Nonnull item, CMPersistentTrackID trackID);
#if __has_include(<opusfile.h>)
#include <opusfile.h>
#endif
#if TARGET_OS_IOS
#include "../guest-rust/guest.h"
#endif
