find_library(_detour Detour REQUIRED)
find_path(_recast_inc DetourNavMesh.h PATH_SUFFIXES recastnavigation REQUIRED)
add_library(RecastNavigation::Detour INTERFACE IMPORTED)
set_target_properties(RecastNavigation::Detour PROPERTIES INTERFACE_LINK_LIBRARIES "${_detour}" INTERFACE_INCLUDE_DIRECTORIES "${_recast_inc}")
