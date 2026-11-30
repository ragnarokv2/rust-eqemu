// oracle shim: the content filter is a marker; the Rust test passes the same markers.
#pragma once
#include <string>
namespace ContentFilterCriteria {
	static std::string apply(std::string table_prefix = "") {
		return table_prefix.empty() ? std::string(" <crit>") : " <crit:" + table_prefix + ">";
	}
}
