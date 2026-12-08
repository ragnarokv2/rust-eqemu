find_library(_mdb mariadb REQUIRED)
find_path(_mdb_inc mysql.h PATH_SUFFIXES mariadb REQUIRED)
add_library(unofficial::libmariadb INTERFACE IMPORTED)
set_target_properties(unofficial::libmariadb PROPERTIES INTERFACE_LINK_LIBRARIES "${_mdb}" INTERFACE_INCLUDE_DIRECTORIES "${_mdb_inc}")
