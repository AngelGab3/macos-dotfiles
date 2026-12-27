#!/usr/bin/env python3
"""Persistent visual Python worker for Sequoia Live.

Speaks JSONL over stdin/stdout (user stdout/stderr are captured separately).
Automatically renders:
- Matplotlib / Seaborn figures -> PNG
- Pandas DataFrames / Series -> structured table + Unicode sparklines + NaN count
- NumPy ndarrays -> stats, 1D sparkline, 2D matrix/heatmap PNG, 3D image PNG
- TensorFlow / Keras models -> layer flowchart + live epoch curve PNG during fit()
- SymPy expressions -> Unicode pretty text

Idle timeout exits cleanly after 600s to keep RAM usage minimal on 8 GB Macs.
Never pre-imports TensorFlow.
"""

from __future__ import annotations

import ast
import io
import json
import math
import os
import select
import sys
import time
import traceback
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from typing import Any, Callable

# Keep a handle to the real protocol stdout before any redirection.
_REAL_OUT = sys.stdout
_CACHE_DIR = Path("/tmp/sequoia_live_cache")
_CACHE_DIR.mkdir(parents=True, exist_ok=True)
_IDLE_TIMEOUT_SEC = 600.0
_FIG_SEQ = 0
_SPARK_BLOCKS = "▁▂▃▄▅▆▇█"

os.environ.setdefault("MPLBACKEND", "Agg")


def _emit(payload: dict[str, Any]) -> None:
    line = json.dumps(payload, ensure_ascii=False, default=str)
    _REAL_OUT.write(line + "\n")
    _REAL_OUT.flush()


def _next_fig_path(prefix: str = "pyfig") -> Path:
    global _FIG_SEQ
    _FIG_SEQ += 1
    _CACHE_DIR.mkdir(parents=True, exist_ok=True)
    return _CACHE_DIR / f"{prefix}_{os.getpid()}_{_FIG_SEQ}_{int(time.time() * 1000)}.png"


def _sparkline(values: Any, width: int = 20) -> str:
    try:
        nums = [float(v) for v in values if v is not None]
        nums = [v for v in nums if math.isfinite(v)]
    except Exception:
        return ""
    if len(nums) < 2:
        return ""
    if len(nums) > width:
        step = len(nums) / float(width)
        sampled = []
        for i in range(width):
            start = int(i * step)
            end = max(start + 1, int((i + 1) * step))
            chunk = nums[start:end]
            sampled.append(sum(chunk) / len(chunk))
        nums = sampled
    lo = min(nums)
    hi = max(nums)
    span = hi - lo
    if span <= 1e-12:
        return _SPARK_BLOCKS[3] * len(nums)
    out = []
    max_idx = len(_SPARK_BLOCKS) - 1
    for v in nums:
        idx = int(round(((v - lo) / span) * max_idx))
        idx = max(0, min(max_idx, idx))
        out.append(_SPARK_BLOCKS[idx])
    return "".join(out)


def _fmt_num(val: Any) -> str:
    try:
        if val is None:
            return "NaN"
        if isinstance(val, bool):
            return "True" if val else "False"
        f = float(val)
        if not math.isfinite(f):
            return str(val)
        if abs(f) >= 1e5 or (0 < abs(f) < 1e-3):
            return f"{f:.3e}"
        if abs(f - round(f)) < 1e-9 and abs(f) < 1e9:
            return str(int(round(f)))
        return f"{f:.4g}"
    except Exception:
        s = str(val)
        return s if len(s) <= 28 else s[:27] + "…"


def _is_mpl_loaded() -> bool:
    return "matplotlib.pyplot" in sys.modules


def _configure_mpl(collected_items: list[dict[str, Any]]) -> None:
    if not _is_mpl_loaded():
        return
    import matplotlib

    try:
        matplotlib.use("Agg", force=False)
    except Exception:
        pass
    import matplotlib.pyplot as plt

    plt.rcParams.update(
        {
            "figure.facecolor": "#f5f6fa",
            "axes.facecolor": "#ffffff",
            "savefig.facecolor": "#f5f6fa",
            "text.color": "#282930",
            "axes.labelcolor": "#454752",
            "xtick.color": "#5f6370",
            "ytick.color": "#5f6370",
            "axes.edgecolor": "#c9cbd6",
            "grid.color": "#e4e6ed",
            "grid.alpha": 0.9,
            "figure.dpi": 140,
            "savefig.bbox": "tight",
            "savefig.pad_inches": 0.14,
        }
    )

    def _capture_show(*_args: Any, **_kwargs: Any) -> None:
        _flush_open_figures(collected_items)

    plt.show = _capture_show  # type: ignore[assignment]


def _flush_open_figures(collected_items: list[dict[str, Any]]) -> int:
    if not _is_mpl_loaded():
        return 0
    import matplotlib.pyplot as plt

    fignums = list(plt.get_fignums())
    count = 0
    for num in fignums:
        try:
            fig = plt.figure(num)
            title = ""
            if getattr(fig, "_suptitle", None) is not None:
                title = str(fig._suptitle.get_text()).strip()
            if not title and fig.axes:
                t = fig.axes[0].get_title()
                if t:
                    title = str(t).strip()
            if not title:
                title = f"Figura {num}"
            png_path = _next_fig_path("pyfig")
            fig.savefig(png_path, format="png", dpi=140, bbox_inches="tight")
            plt.close(fig)
            if png_path.is_file() and png_path.stat().st_size > 0:
                collected_items.append(
                    {"kind": "image", "title": title, "path": str(png_path)}
                )
                count += 1
        except Exception:
            try:
                plt.close(num)
            except Exception:
                pass
    return count


def _render_training_curve(history: dict[str, list[float]], epoch: int) -> Path | None:
    try:
        import matplotlib

        matplotlib.use("Agg", force=False)
        import matplotlib.pyplot as plt

        loss = history.get("loss", [])
        val_loss = history.get("val_loss", [])
        acc_key = next(
            (k for k in ("accuracy", "acc") if k in history and history[k]), None
        )
        val_acc_key = next(
            (k for k in ("val_accuracy", "val_acc") if k in history and history[k]),
            None,
        )
        has_acc = acc_key is not None
        xs = list(range(1, len(loss) + 1))
        if not xs:
            return None

        ncols = 2 if has_acc else 1
        fig, axes = plt.subplots(1, ncols, figsize=(7.2 if has_acc else 4.8, 3.0))
        if ncols == 1:
            axes = [axes]

        ax0 = axes[0]
        ax0.plot(xs, loss, color="#2b5b84", linewidth=2.0, label="loss")
        if val_loss:
            ax0.plot(
                list(range(1, len(val_loss) + 1)),
                val_loss,
                color="#b42318",
                linewidth=1.8,
                linestyle="--",
                label="val_loss",
            )
        ax0.set_title(f"Loss (época {epoch})")
        ax0.set_xlabel("Época")
        ax0.grid(True, alpha=0.5)
        ax0.legend(frameon=False)

        if has_acc and acc_key is not None:
            ax1 = axes[1]
            acc = history[acc_key]
            ax1.plot(
                list(range(1, len(acc) + 1)),
                acc,
                color="#1e6f49",
                linewidth=2.0,
                label=acc_key,
            )
            if val_acc_key is not None:
                vacc = history[val_acc_key]
                ax1.plot(
                    list(range(1, len(vacc) + 1)),
                    vacc,
                    color="#9a5b13",
                    linewidth=1.8,
                    linestyle="--",
                    label=val_acc_key,
                )
            ax1.set_title("Accuracy")
            ax1.set_xlabel("Época")
            ax1.grid(True, alpha=0.5)
            ax1.legend(frameon=False)

        fig.tight_layout()
        png_path = _next_fig_path("tf_epoch")
        fig.savefig(png_path, format="png", dpi=135, bbox_inches="tight")
        plt.close(fig)
        return png_path if png_path.is_file() else None
    except Exception:
        return None


def _install_tf_hook(
    emit_progress: Callable[[list[dict[str, Any]]], None],
    collected_items: list[dict[str, Any]],
) -> None:
    if "tensorflow" not in sys.modules and "keras" not in sys.modules:
        return
    try:
        keras_mod = sys.modules.get("keras")
        if keras_mod is None:
            tf_mod = sys.modules.get("tensorflow")
            keras_mod = getattr(tf_mod, "keras", None)
        if keras_mod is None:
            return
        model_cls = getattr(keras_mod, "Model", None)
        cb_cls = getattr(getattr(keras_mod, "callbacks", None), "Callback", None)
        if model_cls is None or cb_cls is None:
            return

        if getattr(model_cls.fit, "_sequoia_wrapped", False):
            # Update live emitters for this request
            _TF_STATE["emit"] = emit_progress
            _TF_STATE["items"] = collected_items
            return

        orig_fit = model_cls.fit
        _TF_STATE["emit"] = emit_progress
        _TF_STATE["items"] = collected_items

        class _SequoiaEpochCB(cb_cls):  # type: ignore[misc,valid-type]
            def __init__(self) -> None:
                super().__init__()
                self.hist: dict[str, list[float]] = {}
                self.last_emit = 0.0
                self.last_path: str | None = None

            def on_epoch_end(self, epoch: int, logs: dict[str, Any] | None = None) -> None:
                logs = logs or {}
                for k, v in logs.items():
                    try:
                        self.hist.setdefault(k, []).append(float(v))
                    except Exception:
                        pass
                now = time.monotonic()
                if now - self.last_emit < 0.4 and epoch != 0:
                    return
                png = _render_training_curve(self.hist, epoch + 1)
                if png is not None:
                    self.last_emit = now
                    self.last_path = str(png)
                    emitter = _TF_STATE.get("emit")
                    if callable(emitter):
                        emitter(
                            [
                                {
                                    "kind": "image",
                                    "title": f"Entrenamiento Keras (época {epoch + 1})",
                                    "path": str(png),
                                }
                            ]
                        )

            def on_train_end(self, logs: dict[str, Any] | None = None) -> None:
                epochs = len(self.hist.get("loss", []))
                if epochs > 0:
                    png = _render_training_curve(self.hist, epochs)
                    if png is not None:
                        items = _TF_STATE.get("items")
                        if isinstance(items, list):
                            items.append(
                                {
                                    "kind": "image",
                                    "title": f"Entrenamiento Keras ({epochs} épocas)",
                                    "path": str(png),
                                }
                            )

        def _wrapped_fit(self: Any, *args: Any, **kwargs: Any) -> Any:
            cbs = list(kwargs.get("callbacks") or [])
            cbs.append(_SequoiaEpochCB())
            kwargs["callbacks"] = cbs
            return orig_fit(self, *args, **kwargs)

        _wrapped_fit._sequoia_wrapped = True  # type: ignore[attr-defined]
        model_cls.fit = _wrapped_fit
    except Exception:
        pass


_TF_STATE: dict[str, Any] = {"emit": None, "items": None}


def _code_mentions_tf(code: str) -> bool:
    try:
        tree = ast.parse(code)
    except SyntaxError:
        return "tensorflow" in code or "keras" in code
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name.startswith(("tensorflow", "keras")):
                    return True
        elif isinstance(node, ast.ImportFrom) and node.module:
            if node.module.startswith(("tensorflow", "keras")):
                return True
    return False


def _inspect_object(name: str, obj: Any) -> list[dict[str, Any]]:
    items: list[dict[str, Any]] = []
    if obj is None:
        return items

    cls_mod = type(obj).__module__ or ""
    cls_name = type(obj).__name__

    # 1. Pandas DataFrame / Series
    if cls_mod.startswith("pandas") and cls_name in ("DataFrame", "Series"):
        try:
            import pandas as pd

            df = obj.to_frame(name=obj.name or name or "valor") if isinstance(obj, pd.Series) else obj
            total_rows, total_cols = df.shape
            show_rows = min(total_rows, 18)
            show_cols = min(total_cols, 10)
            sub = df.iloc[:show_rows, :show_cols]
            headers = [str(c) for c in sub.columns]
            types = [str(dt) for dt in sub.dtypes]
            rows = []
            for idx_val, (_, row) in zip(sub.index, sub.iterrows()):
                _ = idx_val
                rows.append([_fmt_num(v) if not pd.isna(v) else "NaN" for v in row.tolist()])

            sparklines: dict[str, str] = {}
            for col in sub.columns:
                try:
                    if pd.api.types.is_numeric_dtype(df[col]):
                        vals = df[col].dropna().to_numpy()
                        sp = _sparkline(vals[:200], 12)
                        if sp:
                            sparklines[str(col)] = sp
                except Exception:
                    pass

            nan_count = int(df.isna().sum().sum())
            cols_note = f" (mostrando {show_cols}/{total_cols} cols)" if show_cols < total_cols else ""
            title = f"{name or 'resultado'} · {cls_name} ({total_rows}×{total_cols})"
            footer = f"NaN: {nan_count} · Filas: {show_rows}/{total_rows}{cols_note}"
            items.append(
                {
                    "kind": "table",
                    "title": title,
                    "headers": headers,
                    "types": types,
                    "rows": rows,
                    "sparklines": sparklines,
                    "footer": footer,
                }
            )
            return items
        except Exception:
            pass

    # 2. NumPy ndarray
    if cls_mod.startswith("numpy") and cls_name == "ndarray":
        try:
            import numpy as np

            shape = list(obj.shape)
            dtype = str(obj.dtype)
            summary_lines = [f"shape={tuple(shape)}  dtype={dtype}"]
            is_numeric = np.issubdtype(obj.dtype, np.number) or np.issubdtype(obj.dtype, np.bool_)
            if is_numeric and obj.size > 0:
                arr_f = obj.astype(float, copy=False)
                lo = float(np.nanmin(arr_f))
                hi = float(np.nanmax(arr_f))
                mean = float(np.nanmean(arr_f))
                std = float(np.nanstd(arr_f))
                nans = int(np.isnan(arr_f).sum())
                summary_lines.append(
                    f"min={_fmt_num(lo)}  max={_fmt_num(hi)}  mean={_fmt_num(mean)}  std={_fmt_num(std)}  NaN={nans}"
                )
                if obj.ndim == 1:
                    sp = _sparkline(arr_f[:400], 28)
                    if sp:
                        summary_lines.append(f"tendencia: {sp}")
                    sample = ", ".join(_fmt_num(v) for v in obj[:10])
                    suffix = ", …" if obj.shape[0] > 10 else ""
                    summary_lines.append(f"[{sample}{suffix}]")
                elif obj.ndim == 2:
                    r, c = obj.shape
                    if r <= 12 and c <= 12:
                        for ri in range(r):
                            row_s = "  ".join(f"{_fmt_num(obj[ri, ci]):>7}" for ci in range(c))
                            summary_lines.append(f"│ {row_s} │")
                    else:
                        # Render heatmap PNG
                        try:
                            import matplotlib

                            matplotlib.use("Agg", force=False)
                            import matplotlib.pyplot as plt

                            fig, ax = plt.subplots(figsize=(5.2, 3.8))
                            im = ax.imshow(arr_f, aspect="auto", cmap="viridis")
                            fig.colorbar(im, ax=ax, shrink=0.85)
                            ax.set_title(f"{name or 'array'} ({r}×{c})")
                            png_path = _next_fig_path("heatmap")
                            fig.savefig(png_path, format="png", dpi=135, bbox_inches="tight")
                            plt.close(fig)
                            if png_path.is_file():
                                items.append(
                                    {
                                        "kind": "image",
                                        "title": f"{name or 'array'} · Heatmap ({r}×{c})",
                                        "path": str(png_path),
                                    }
                                )
                        except Exception:
                            pass
                elif obj.ndim == 3 and obj.shape[2] in (3, 4):
                    try:
                        import matplotlib

                        matplotlib.use("Agg", force=False)
                        import matplotlib.pyplot as plt

                        fig, ax = plt.subplots(figsize=(4.6, 4.0))
                        ax.imshow(obj)
                        ax.axis("off")
                        ax.set_title(f"{name or 'imagen'} ({obj.shape[0]}×{obj.shape[1]})")
                        png_path = _next_fig_path("npimg")
                        fig.savefig(png_path, format="png", dpi=135, bbox_inches="tight")
                        plt.close(fig)
                        if png_path.is_file():
                            items.append(
                                {
                                    "kind": "image",
                                    "title": f"{name or 'imagen'} ({obj.shape[0]}×{obj.shape[1]}×{obj.shape[2]})",
                                    "path": str(png_path),
                                }
                            )
                    except Exception:
                        pass

            items.append(
                {
                    "kind": "array",
                    "title": f"{name or 'resultado'} · ndarray",
                    "lines": summary_lines,
                }
            )
            return items
        except Exception:
            pass

    # 3. Keras / TensorFlow Model -> layer flowchart
    if hasattr(obj, "layers") and hasattr(obj, "count_params"):
        try:
            total_params = int(obj.count_params())
            diagram_lines: list[str] = []
            layers = list(getattr(obj, "layers", []))
            for idx, layer in enumerate(layers[:24]):
                lname = getattr(layer, "name", f"layer_{idx}")
                lcls = type(layer).__name__
                out_shape = "?"
                for attr in ("output_shape",):
                    if hasattr(layer, attr):
                        try:
                            out_shape = str(getattr(layer, attr))
                            break
                        except Exception:
                            pass
                if out_shape == "?" and hasattr(layer, "output"):
                    try:
                        out_shape = str(tuple(layer.output.shape))
                    except Exception:
                        pass
                act = ""
                if hasattr(layer, "activation"):
                    af = getattr(layer, "activation", None)
                    aname = getattr(af, "__name__", "")
                    if aname and aname != "linear":
                        act = f" · {aname}"
                try:
                    lparams = int(layer.count_params())
                except Exception:
                    lparams = 0
                diagram_lines.append(
                    f"╭─ {lname} ({lcls}){act}"
                )
                diagram_lines.append(
                    f"╰─ out: {out_shape}  ·  {lparams:,} params"
                )
                if idx + 1 < len(layers[:24]):
                    diagram_lines.append("        ↓")
            if len(layers) > 24:
                diagram_lines.append(f"… (+{len(layers) - 24} capas más)")
            items.append(
                {
                    "kind": "diagram",
                    "title": f"{name or cls_name} · {cls_name} ({total_params:,} params)",
                    "lines": diagram_lines,
                }
            )
            return items
        except Exception:
            pass

    # 4. SymPy expression
    if cls_mod.startswith("sympy"):
        try:
            import sympy

            pretty = sympy.pretty(obj, use_unicode=True)
            items.append(
                {
                    "kind": "text",
                    "title": f"{name or 'resultado'} · SymPy",
                    "lines": pretty.splitlines()[:40],
                }
            )
            return items
        except Exception:
            pass

    # Fallback repr for explicit show()/expression result
    rep = repr(obj)
    if len(rep) > 1200:
        rep = rep[:1200] + "\n…"
    items.append(
        {
            "kind": "text",
            "title": name or cls_name,
            "lines": rep.splitlines()[:24],
        }
    )
    return items


def _obj_signature(obj: Any) -> tuple[Any, ...] | None:
    cls_mod = type(obj).__module__ or ""
    cls_name = type(obj).__name__
    if cls_mod.startswith("pandas") and cls_name in ("DataFrame", "Series"):
        return ("pd", id(obj), getattr(obj, "shape", None))
    if cls_mod.startswith("numpy") and cls_name == "ndarray":
        return ("np", id(obj), getattr(obj, "shape", None))
    if hasattr(obj, "layers") and hasattr(obj, "count_params"):
        return ("keras", id(obj), len(getattr(obj, "layers", [])))
    return None


def main() -> None:
    user_ns: dict[str, Any] = {"__name__": "__main__"}

    while True:
        try:
            ready, _, _ = select.select([sys.stdin], [], [], _IDLE_TIMEOUT_SEC)
        except Exception:
            break
        if not ready:
            break
        raw_line = sys.stdin.readline()
        if not raw_line:
            break
        raw_line = raw_line.strip()
        if not raw_line:
            continue

        try:
            req = json.loads(raw_line)
        except Exception as exc:
            _emit({"type": "result", "ok": False, "error": f"JSON inválido: {exc}", "items": []})
            continue

        req_id = req.get("id", 0)
        cmd = req.get("cmd", "exec")

        if cmd == "ping":
            _emit({"id": req_id, "type": "pong", "ok": True})
            continue
        if cmd == "quit":
            _emit({"id": req_id, "type": "bye", "ok": True})
            break
        if cmd == "reset":
            user_ns.clear()
            user_ns["__name__"] = "__main__"
            _emit({"id": req_id, "type": "result", "ok": True, "items": [], "elapsed_ms": 0})
            continue

        code = str(req.get("code", ""))
        filename = str(req.get("filename", "<sequoia>"))
        cwd = req.get("cwd")
        t0 = time.monotonic()
        collected_items: list[dict[str, Any]] = []
        stdout_buf = io.StringIO()
        stderr_buf = io.StringIO()
        shown_any = False

        def _show(obj: Any, title: str | None = None) -> Any:
            nonlocal shown_any
            shown_any = True
            collected_items.extend(_inspect_object(title or "", obj))
            return obj

        def _emit_progress(progress_items: list[dict[str, Any]]) -> None:
            _emit({"id": req_id, "type": "progress", "items": progress_items})

        user_ns["show"] = _show

        if cwd and isinstance(cwd, str) and os.path.isdir(cwd):
            try:
                os.chdir(cwd)
                if cwd not in sys.path:
                    sys.path.insert(0, cwd)
            except Exception:
                pass

        before_sigs: dict[str, tuple[Any, ...]] = {}
        for k, v in user_ns.items():
            if not k.startswith("_") and k != "show":
                sig = _obj_signature(v)
                if sig is not None:
                    before_sigs[k] = sig

        _configure_mpl(collected_items)
        if _code_mentions_tf(code):
            try:
                import tensorflow  # noqa: F401
            except Exception:
                pass
            _install_tf_hook(_emit_progress, collected_items)

        ok = True
        error_text = ""
        last_expr_val: Any = None
        has_last_expr = False

        try:
            tree = ast.parse(code, filename=filename)
            with redirect_stdout(stdout_buf), redirect_stderr(stderr_buf):
                if tree.body and isinstance(tree.body[-1], ast.Expr):
                    exec_body = ast.Module(body=tree.body[:-1], type_ignores=[])
                    if exec_body.body:
                        exec(compile(exec_body, filename, "exec"), user_ns, user_ns)
                    _configure_mpl(collected_items)
                    expr = ast.Expression(body=tree.body[-1].value)
                    ast.fix_missing_locations(expr)
                    last_expr_val = eval(compile(expr, filename, "eval"), user_ns, user_ns)
                    has_last_expr = True
                else:
                    exec(compile(tree, filename, "exec"), user_ns, user_ns)
        except BaseException as exc:
            if isinstance(exc, SystemExit):
                ok = exc.code in (0, None)
                if not ok:
                    error_text = f"SystemExit({exc.code})"
            else:
                ok = False
                tb = traceback.extract_tb(exc.__traceback__)
                # Keep user-relevant frames cleanly
                short_tb = []
                for fr in tb[-4:]:
                    short_tb.append(f"  {Path(fr.filename).name}:{fr.lineno} in {fr.name}: {fr.line}")
                error_text = f"{type(exc).__name__}: {exc}"
                if short_tb:
                    error_text += "\n" + "\n".join(short_tb)

        _configure_mpl(collected_items)
        _install_tf_hook(_emit_progress, collected_items)
        fig_count = _flush_open_figures(collected_items)

        if has_last_expr and last_expr_val is not None and not shown_any:
            collected_items.extend(_inspect_object("salida", last_expr_val))
            shown_any = True

        # If nothing explicit was plotted/shown, auto-preview up to 3 new/updated rich objects
        if ok and fig_count == 0 and not shown_any:
            auto_count = 0
            for k in reversed(list(user_ns.keys())):
                if k.startswith("_") or k == "show":
                    continue
                sig = _obj_signature(user_ns[k])
                if sig is None:
                    continue
                if before_sigs.get(k) != sig:
                    collected_items.extend(_inspect_object(k, user_ns[k]))
                    auto_count += 1
                    if auto_count >= 3:
                        break

        out_text = stdout_buf.getvalue()
        err_text = stderr_buf.getvalue()
        if out_text.strip():
            collected_items.append(
                {"kind": "stdout", "title": "stdout", "lines": out_text.rstrip().splitlines()[:80]}
            )
        if err_text.strip():
            collected_items.append(
                {"kind": "stderr", "title": "stderr", "lines": err_text.rstrip().splitlines()[:40]}
            )

        elapsed_ms = int(round((time.monotonic() - t0) * 1000))
        _emit(
            {
                "id": req_id,
                "type": "result",
                "ok": ok,
                "error": error_text,
                "items": collected_items,
                "elapsed_ms": elapsed_ms,
            }
        )


if __name__ == "__main__":
    main()
