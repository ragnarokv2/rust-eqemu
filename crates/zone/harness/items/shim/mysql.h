// SPDX-License-Identifier: GPL-3.0-or-later
// Stand-in for MariaDB's mysql.h: the oracle never touches a database, the headers only need the type names.
#pragma once
typedef struct st_mysql MYSQL;
typedef struct st_mysql_res MYSQL_RES;
typedef struct st_mysql_field { char *name; } MYSQL_FIELD;
typedef struct st_mysql_bind { void *buffer; } MYSQL_BIND;
typedef struct st_mysql_stmt MYSQL_STMT;
typedef char **MYSQL_ROW;
#define MYSQL_VERSION_ID 100000
enum enum_mysql_set_option { MYSQL_OPTION_MULTI_STATEMENTS_ON, MYSQL_OPTION_MULTI_STATEMENTS_OFF };
inline int mysql_set_server_option(MYSQL *, enum_mysql_set_option) { return 0; }
inline unsigned long *mysql_fetch_lengths(MYSQL_RES *) { return nullptr; }
inline void mysql_free_result(MYSQL_RES *) {}
inline unsigned int mysql_num_fields(MYSQL_RES *) { return 0; }
inline unsigned long long mysql_num_rows(MYSQL_RES *) { return 0; }
inline bool mysql_stmt_free_result(MYSQL_STMT *) { return false; }
