find_library(_uv uv REQUIRED)
add_library(libuv::uv INTERFACE IMPORTED)
set_target_properties(libuv::uv PROPERTIES INTERFACE_LINK_LIBRARIES "${_uv}")
