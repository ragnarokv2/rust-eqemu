find_library(_sodium sodium REQUIRED)
add_library(unofficial-sodium::sodium INTERFACE IMPORTED)
set_target_properties(unofficial-sodium::sodium PROPERTIES INTERFACE_LINK_LIBRARIES "${_sodium}")
