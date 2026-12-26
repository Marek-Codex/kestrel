# Kestrel v1.1.1 CMake Package Config
get_filename_component(_KESTREL_PREFIX "${CMAKE_CURRENT_LIST_DIR}/.." ABSOLUTE)

if(NOT TARGET Kestrel::kestrel)
    add_library(Kestrel::kestrel SHARED IMPORTED)
    set_target_properties(Kestrel::kestrel PROPERTIES
        IMPORTED_LOCATION "${_KESTREL_PREFIX}/bin/kestrel.dll"
        IMPORTED_IMPLIB "${_KESTREL_PREFIX}/lib/kestrel.dll.lib"
        INTERFACE_INCLUDE_DIRECTORIES "${_KESTREL_PREFIX}/include"
    )
endif()

set(KESTREL_FOUND TRUE)
set(KESTREL_VERSION "1.1.1")
