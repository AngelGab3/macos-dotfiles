#ifndef SEQUOIA_SPLOT_H
#define SEQUOIA_SPLOT_H

#include <stdio.h>

/*
 * Zero-dependency visual plotting header for Sequoia Live (C99/C11).
 * Include with: #include "splot.h"
 * sequoia-live automatically passes -I<scripts>/live to clang and intercepts
 * @SPLOT_* markers to render Braille charts, bar charts, matrices, and tables.
 */

static inline void splot_line(const char *title, const double *x, const double *y, int n) {
    if (!y || n <= 0) return;
    printf("@SPLOT_LINE|%s|", title ? title : "Linea");
    for (int i = 0; i < n; i++) {
        double xv = x ? x[i] : (double)i;
        if (i > 0) putchar(';');
        printf("%.6g,%.6g", xv, y[i]);
    }
    putchar('\n');
    fflush(stdout);
}

static inline void splot_scatter(const char *title, const double *x, const double *y, int n) {
    if (!x || !y || n <= 0) return;
    printf("@SPLOT_SCATTER|%s|", title ? title : "Dispersion");
    for (int i = 0; i < n; i++) {
        if (i > 0) putchar(';');
        printf("%.6g,%.6g", x[i], y[i]);
    }
    putchar('\n');
    fflush(stdout);
}

static inline void splot_bar(const char *title, const char *const *labels, const double *vals, int n) {
    if (!vals || n <= 0) return;
    printf("@SPLOT_BAR|%s|", title ? title : "Barras");
    for (int i = 0; i < n; i++) {
        if (i > 0) putchar(';');
        if (labels && labels[i]) {
            printf("%s:%.6g", labels[i], vals[i]);
        } else {
            printf("%d:%.6g", i, vals[i]);
        }
    }
    putchar('\n');
    fflush(stdout);
}

static inline void splot_matrix(const char *title, const double *m, int rows, int cols) {
    if (!m || rows <= 0 || cols <= 0) return;
    printf("@SPLOT_MATRIX|%s|%d|%d|", title ? title : "Matriz", rows, cols);
    int total = rows * cols;
    for (int i = 0; i < total; i++) {
        if (i > 0) putchar(',');
        printf("%.6g", m[i]);
    }
    putchar('\n');
    fflush(stdout);
}

static inline void splot_table_begin(const char *title, const char *headers_csv) {
    printf("@SPLOT_TABLE_BEGIN|%s|%s\n", title ? title : "Tabla", headers_csv ? headers_csv : "");
    fflush(stdout);
}

static inline void splot_table_row(const char *row_csv) {
    printf("@SPLOT_TABLE_ROW|%s\n", row_csv ? row_csv : "");
    fflush(stdout);
}

static inline void splot_table_end(void) {
    printf("@SPLOT_TABLE_END\n");
    fflush(stdout);
}

#endif /* SEQUOIA_SPLOT_H */
