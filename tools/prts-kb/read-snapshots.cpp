#include "simdjson.h"

#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

namespace fs = std::filesystem;
using simdjson::dom::element;

namespace {
std::string quote(std::string_view value) {
    constexpr char hex[] = "0123456789abcdef";
    std::string out{"\""};
    for (unsigned char c : value) {
        if (c == '"' || c == '\\') {
            out += '\\';
            out += static_cast<char>(c);
        } else if (c < 0x20) {
            out += "\\u00";
            out += hex[c >> 4];
            out += hex[c & 15];
        } else {
            out += static_cast<char>(c);
        }
    }
    out += '"';
    return out;
}

size_t unicode_scalars(std::string_view text) {
    // The parser has already validated UTF-8. Count non-continuation bytes.
    size_t count = 0;
    for (unsigned char c : text) {
        count += (c & 0xc0) != 0x80;
    }
    return count;
}

std::string project(simdjson::dom::parser& parser, const fs::path& path) {
    std::ifstream source(path, std::ios::binary);
    if (!source) {
        throw std::runtime_error("cannot open snapshot");
    }
    const std::string bytes((std::istreambuf_iterator<char>(source)), {});
    auto page = parser.parse(bytes).get_object().value();
    const auto title = page["title"].get_string().value();
    const auto id = page["pageid"].get_uint64().value();
    const auto revision = page["revid"].get_uint64().value();
    if (title.empty() || id == 0 || revision == 0) {
        throw std::runtime_error("invalid snapshot identity");
    }
    const element timestamp = page["timestamp"].value();
    const auto sections = page["sections"].get_array().value();
    const auto text = page["text"].get_string().value();
    std::string out = "{\"file\":" + quote(path.filename().u8string()) +
        ",\"title\":" + quote(title) + ",\"pageid\":" + std::to_string(id) +
        ",\"revid\":" + std::to_string(revision) +
        ",\"timestamp\":" + (timestamp.is_null() ? std::string("null") : quote(timestamp.get_string().value())) +
        ",\"section_count\":" + std::to_string(sections.size()) +
        ",\"chars\":" + std::to_string(unicode_scalars(text)) +
        ",\"url\":" + quote(page["url"].get_string().value()) +
        ",\"license\":" + quote(page["license"].get_string().value()) +
        ",\"license_url\":" + quote(page["license_url"].get_string().value()) + "}";
    return out;
}
}  // namespace

#if defined(_WIN32)
int wmain(int argc, wchar_t** argv) {
#else
int main(int argc, char** argv) {
#endif
    if (argc != 2) {
        std::cerr << "usage: read-snapshots DIRECTORY\n";
        return 2;
    }
    try {
        simdjson::dom::parser parser;
        std::vector<std::string> entries;
        for (const auto& entry : fs::directory_iterator(argv[1])) {
            if (!entry.is_regular_file() || entry.path().extension() != ".json") {
                continue;
            }
            try {
                entries.push_back(project(parser, entry.path()));
            } catch (const std::exception& err) {
                throw std::runtime_error(entry.path().filename().u8string() + ": " + err.what());
            }
        }
        std::cout << '[';
        for (size_t i = 0; i < entries.size(); ++i) {
            if (i != 0) {
                std::cout << ',';
            }
            std::cout << entries[i];
        }
        std::cout << "]\n";
        return 0;
    } catch (const std::exception& err) {
        std::cerr << err.what() << '\n';
        return 1;
    }
}
