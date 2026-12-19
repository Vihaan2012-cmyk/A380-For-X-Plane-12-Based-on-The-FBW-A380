#include "platform.h"

#include <string>

#include <windows.h>
#include <objbase.h>

#include "include/ports/SkTypeface_win.h"

namespace a380::platform {

sk_sp<SkFontMgr> font_manager() {
    static bool com = [] {
        CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        return true;
    }();
    (void)com;
    return SkFontMgr_New_DirectWrite();
}

// Relative to X-Plane's own folder, as every other platform already is: the
// plugin passes A380_FONT_DIR and A380_AMDB_DIR anyway, and a build machine's
// install path has no business shipping inside the library.
std::string default_font_dir() { return "html_ui/Fonts"; }

std::string default_amdb_dir() { return "Output/fbw-a380x/amdb"; }

}  // namespace a380::platform
