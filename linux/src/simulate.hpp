#pragma once

#include "mapping.hpp"
#include "profile.hpp"

#include <iostream>
#include <string>

namespace padrelay {

std::string format_xbox_report(const XboxReport& r);

// Runs deterministic simulated mapping script from `in`, writing traces/errors to `out`/`err`.
// Returns 0 if all assertions pass, non-zero otherwise.
int run_simulation_script(const Profile& profile, std::istream& in,
                          std::ostream& out, std::ostream& err);

// Runs a built-in verification sequence against `profile` (testing every mapped control)
int run_builtin_simulation(const Profile& profile, std::ostream& out);

}  // namespace padrelay
