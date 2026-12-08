# the three Boost libraries upstream asks for are header only; Ubuntu ships no per-component config for them
foreach(_c dynamic_bitset foreach tuple)
  add_library(Boost::${_c} INTERFACE IMPORTED)
  set(Boost_${_c}_FOUND TRUE)
endforeach()
set(Boost_FOUND TRUE)
