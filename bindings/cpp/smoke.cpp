// Link and run against the actual shared library. No assertion depends on NDEBUG.
#include "universal_translator.hpp"

#include <iostream>
#include <type_traits>

int main() {
    using namespace universal_translator;
    static_assert(!std::is_copy_constructible_v<CancelToken>);
    static_assert(std::is_nothrow_move_constructible_v<CancelToken>);
    const Client client;
    CancelToken original;
    const auto* raw = original.raw();
    CancelToken moved(std::move(original));
    CancelToken assigned;
    assigned = std::move(moved);
    if (!raw || original.raw() || moved.raw() || assigned.raw() != raw) return 1;
    assigned.cancel();
    assigned.cancel();
    const auto version = client.version_json();
    if (version.find("\"abi_version\"") == std::string::npos ||
        version.find("\"denied\"") == std::string::npos) return 2;
    const auto result = client.detect_language_json(
        "Der Zug nach Berlin f\u00e4hrt morgen um neun Uhr von Gleis vier ab.");
    if (result.find("\"de\"") == std::string::npos) return 3;
    const auto report = client.discover_text_json("kalora mepi tano. kalora mepi pira.");
    if (report.find("\"token_count\"") == std::string::npos) return 4;
    std::cout << version << '\n';
}
