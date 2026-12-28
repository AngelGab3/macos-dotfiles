-- Sequoia Clickable Winbar Buttons & Action Palette (:SequoiaMenu / :ColabPicker)
-- Monochrome neutral by default; colored ONLY when the corresponding feature/runtime is active.

if not _G._sequoia_buttons_loaded then
  _G._sequoia_buttons_loaded = true
  vim.schedule(function()
    vim.opt.mouse = "a"

    local uv = vim.uv or vim.loop
    local enabled = true
    local btn_actions = {}
    local colab_selected_accel = nil
    local colab_connecting = false
    local colab_connect_deadline = 0

    local IGNORED_FT = {
      ["neo-tree"] = true,
      ["lazy"] = true,
      ["mason"] = true,
      ["help"] = true,
      ["qf"] = true,
      ["trouble"] = true,
      ["TelescopePrompt"] = true,
      ["dashboard"] = true,
      ["alpha"] = true,
      ["oil"] = true,
      ["NvimTree"] = true,
      ["noice"] = true,
      ["notify"] = true,
      ["which-key"] = true,
    }

    local function apply_highlights()
      local light = vim.o.background ~= "dark"
      if light then
        vim.api.nvim_set_hl(0, "SequoiaBarBg", { fg = "#5f6370", bg = "#e6e7ee" })
        vim.api.nvim_set_hl(0, "SequoiaBarTitle", { fg = "#282930", bg = "#e6e7ee", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtn", { fg = "#454752", bg = "#dcdde6" })
        vim.api.nvim_set_hl(0, "SequoiaBtnMuted", { fg = "#8b8f9c", bg = "#e2e3eb" })
        vim.api.nvim_set_hl(0, "SequoiaBtnGreen", { fg = "#1e6f49", bg = "#d7ebe0", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtnBlue", { fg = "#2b5b84", bg = "#d8e4f0", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtnAmber", { fg = "#9a5b13", bg = "#f2e7d5", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtnRed", { fg = "#b42318", bg = "#f3dcdc", bold = true })
      else
        vim.api.nvim_set_hl(0, "SequoiaBarBg", { fg = "#9aa0b2", bg = "#1f222a" })
        vim.api.nvim_set_hl(0, "SequoiaBarTitle", { fg = "#eef0f5", bg = "#1f222a", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtn", { fg = "#cfd4e2", bg = "#2b303c" })
        vim.api.nvim_set_hl(0, "SequoiaBtnMuted", { fg = "#686f82", bg = "#242832" })
        vim.api.nvim_set_hl(0, "SequoiaBtnGreen", { fg = "#8ce0b3", bg = "#20382d", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtnBlue", { fg = "#8fc3f0", bg = "#203042", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtnAmber", { fg = "#f0be7a", bg = "#3a2f1e", bold = true })
        vim.api.nvim_set_hl(0, "SequoiaBtnRed", { fg = "#f59d96", bg = "#3d2224", bold = true })
      end
    end

    local function run_cmd(cmd_str)
      return function()
        local ok, err = pcall(vim.cmd, cmd_str)
        if not ok then
          vim.notify("Sequoia: " .. tostring(err), vim.log.levels.WARN)
        end
      end
    end

    local function find_sibling_pdf(bufnr)
      local path = vim.api.nvim_buf_get_name(bufnr)
      if path == "" then
        return nil
      end
      local pdf = vim.fn.fnamemodify(path, ":p:r") .. ".pdf"
      if vim.fn.filereadable(pdf) == 1 then
        return pdf
      end
      if vim.bo[bufnr].filetype == "markdown" then
        local dir = vim.fn.fnamemodify(path, ":h")
        local lines = vim.api.nvim_buf_get_lines(bufnr, 0, 30, false)
        for _, line in ipairs(lines) do
          local ref = line:match('pdf:%s*"?%[%[([^%]]+%.pdf)%]%]"?')
          if ref then
            local cand = dir .. "/" .. ref
            if vim.fn.filereadable(cand) == 1 then
              return cand
            end
          end
        end
      end
      return nil
    end

    local function open_sibling_pdf()
      local path = vim.api.nvim_buf_get_name(0)
      if path == "" then
        vim.notify("Sequoia: el buffer no tiene archivo guardado", vim.log.levels.WARN)
        return
      end
      local pdf = find_sibling_pdf(0)
      if not pdf then
        local expected = vim.fn.fnamemodify(path, ":t:r") .. ".pdf"
        vim.notify("Sequoia: no se encontró PDF hermano (" .. expected .. ")", vim.log.levels.WARN)
        return
      end
      if vim.bo.filetype == "typst" and vim.fn.executable("sioyek") == 1 then
        vim.fn.jobstart({ "sioyek", pdf }, { detach = true })
      elseif vim.fn.isdirectory("/Applications/Skim.app") == 1 then
        vim.fn.jobstart({ "open", "-a", "Skim", pdf }, { detach = true })
      else
        vim.fn.jobstart({ "open", pdf }, { detach = true })
      end
    end

    local function open_notebooklm(with_current_file)
      local kitty_win = vim.fn.expand("~/Scripts/kitty_win.sh")
      local nlm_tui = vim.fn.expand("~/Scripts/bin/sequoia-notebook")
      if vim.fn.executable(nlm_tui) ~= 1 then
        vim.notify("Sequoia: no se encontró " .. nlm_tui, vim.log.levels.ERROR)
        return
      end
      local cmd = {
        "/bin/bash",
        kitty_win,
        "--title",
        "NotebookLM",
        "-o",
        "remember_window_size=no",
        "-o",
        "initial_window_width=136c",
        "-o",
        "initial_window_height=38c",
        nlm_tui,
      }
      if with_current_file then
        local path = vim.api.nvim_buf_get_name(0)
        if path == "" then
          vim.notify("Sequoia: guarda el archivo antes de enviarlo a NotebookLM", vim.log.levels.WARN)
          return
        end
        if vim.bo.filetype == "tex" then
          local sibling = vim.fn.fnamemodify(path, ":p:r") .. ".pdf"
          if vim.fn.filereadable(sibling) == 1 then
            path = sibling
          end
        end
        table.insert(cmd, "--add-source")
        table.insert(cmd, path)
      end
      vim.fn.jobstart(cmd, { detach = true })
    end

    local function get_colab_ready()
      local ok, proxy = pcall(require, "colab.proxy")
      if ok and type(proxy.is_ready) == "function" then
        local r_ok, ready = pcall(proxy.is_ready)
        if r_ok then
          return ready == true
        end
      end
      return false
    end

    local function get_live_status()
      if type(_G.SequoiaLiveStatus) == "function" then
        local ok, st = pcall(_G.SequoiaLiveStatus)
        if ok and type(st) == "table" then
          return st
        end
      end
      return {}
    end

    local function should_show_winbar(winid, bufnr)
      if not enabled then
        return false
      end
      if not vim.api.nvim_win_is_valid(winid) or not vim.api.nvim_buf_is_valid(bufnr) then
        return false
      end
      local wcfg = vim.api.nvim_win_get_config(winid)
      if wcfg.relative and wcfg.relative ~= "" then
        return false
      end
      local bt = vim.bo[bufnr].buftype
      if bt ~= "" then
        return false
      end
      local ft = vim.bo[bufnr].filetype
      if IGNORED_FT[ft] or vim.startswith(ft, "snacks_") then
        return false
      end
      return true
    end

    local function register_btn(bufnr, slot, label, hl, fn)
      local id = bufnr * 100 + slot
      btn_actions[id] = fn
      return string.format("%%#%s#%%%d@v:lua.SequoiaBtnClick@ %s %%X%%#SequoiaBarBg#", hl, id, label)
    end

    local function build_winbar(bufnr)
      for k in pairs(btn_actions) do
        if math.floor(k / 100) == bufnr then
          btn_actions[k] = nil
        end
      end

      local ft = vim.bo[bufnr].filetype
      local fname = vim.fn.fnamemodify(vim.api.nvim_buf_get_name(bufnr), ":t")
      if fname == "" then
        fname = "[Sin nombre]"
      end
      local mod = vim.bo[bufnr].modified and " ●" or ""
      local left = string.format("%%#SequoiaBarTitle# %s%s %%#SequoiaBarBg#", fname, mod)

      local colab_ready = get_colab_ready()
      if colab_ready then
        colab_connecting = false
      elseif colab_connecting and uv.now() > colab_connect_deadline then
        colab_connecting = false
      end
      local molten_attached = (vim.b[bufnr].colab_molten_attached == true) or colab_ready
      local live = get_live_status()

      local pills = {}
      if ft == "python" then
        local colab_label = "☁ Colab ▾"
        local colab_hl = "SequoiaBtn"
        if colab_ready then
          colab_label = string.format("☁ %s ●", colab_selected_accel or "Colab")
          colab_hl = "SequoiaBtnBlue"
        elseif colab_connecting then
          colab_label = "☁ Conectando…"
          colab_hl = "SequoiaBtnAmber"
        end
        pills = {
          register_btn(bufnr, 1, "▶ Run", "SequoiaBtn", run_cmd("SequoiaLiveRun")),
          register_btn(bufnr, 2, "▶ Celda", "SequoiaBtn", run_cmd("SequoiaLiveCell")),
          register_btn(bufnr, 3, colab_label, colab_hl, function()
            vim.cmd("ColabPicker")
          end),
          register_btn(bufnr, 4, "▶ Eval", molten_attached and "SequoiaBtnGreen" or "SequoiaBtn", run_cmd("MoltenEvaluateLine")),
          register_btn(bufnr, 5, "■ Stop", colab_ready and "SequoiaBtnRed" or "SequoiaBtnMuted", function()
            colab_connecting = false
            run_cmd("ColabStop")()
          end),
          register_btn(bufnr, 6, "◉ Live", live.panel_open and "SequoiaBtnGreen" or "SequoiaBtn", run_cmd("SequoiaLiveToggle")),
        }
      elseif ft == "c" or ft == "cpp" then
        pills = {
          register_btn(bufnr, 1, "▶ Run", "SequoiaBtn", run_cmd("SequoiaLiveRun")),
          register_btn(bufnr, 2, "⎇ Flow", live.cfg_live and "SequoiaBtnBlue" or "SequoiaBtn", run_cmd("SequoiaLiveFlowchart")),
          register_btn(bufnr, 3, "◉ Live", live.panel_open and "SequoiaBtnGreen" or "SequoiaBtn", run_cmd("SequoiaLiveToggle")),
        }
      elseif ft == "tex" or ft == "plaintex" then
        local has_pdf = find_sibling_pdf(bufnr) ~= nil
        pills = {
          register_btn(bufnr, 1, "✎ LaTeX", "SequoiaBtn", run_cmd("KandlyLatex")),
          register_btn(bufnr, 2, "◈ TikZ", "SequoiaBtn", run_cmd("KandlyTikz")),
          register_btn(bufnr, 3, "◫ PDF", has_pdf and "SequoiaBtnGreen" or "SequoiaBtn", open_sibling_pdf),
          register_btn(bufnr, 4, "◉ Live", live.panel_open and "SequoiaBtnGreen" or "SequoiaBtn", run_cmd("SequoiaLiveToggle")),
        }
      elseif ft == "typst" then
        local has_pdf = find_sibling_pdf(bufnr) ~= nil
        pills = {
          register_btn(bufnr, 1, "✎ LaTeX", "SequoiaBtn", run_cmd("KandlyLatex")),
          register_btn(bufnr, 2, "◫ PDF", has_pdf and "SequoiaBtnGreen" or "SequoiaBtn", open_sibling_pdf),
          register_btn(bufnr, 3, "◉ Preview", "SequoiaBtn", run_cmd("TypstPreviewToggle")),
        }
      elseif ft == "markdown" then
        local has_pdf = find_sibling_pdf(bufnr) ~= nil
        pills = {
          register_btn(bufnr, 1, "✎ LaTeX", "SequoiaBtn", run_cmd("KandlyLatex")),
          register_btn(bufnr, 2, "◈ TikZ", "SequoiaBtn", run_cmd("KandlyTikz")),
          register_btn(bufnr, 3, "◫ PDF", has_pdf and "SequoiaBtnGreen" or "SequoiaBtn", open_sibling_pdf),
          register_btn(bufnr, 4, "◉ Inline", live.inline_enabled and "SequoiaBtnGreen" or "SequoiaBtn", run_cmd("SequoiaInlineToggle")),
        }
      else
        local is_mod = vim.bo[bufnr].modified
        pills = {
          register_btn(bufnr, 1, "💾 Guardar", is_mod and "SequoiaBtnBlue" or "SequoiaBtn", run_cmd("write")),
        }
      end

      table.insert(pills, register_btn(bufnr, 99, "⋮ Menú", "SequoiaBtn", function()
        vim.cmd("SequoiaMenu")
      end))

      return left .. "%=" .. table.concat(pills, " ") .. " "
    end

    local function update_winbar(winid)
      winid = winid or vim.api.nvim_get_current_win()
      if not vim.api.nvim_win_is_valid(winid) then
        return
      end
      local bufnr = vim.api.nvim_win_get_buf(winid)
      local next_wb = ""
      if should_show_winbar(winid, bufnr) then
        next_wb = build_winbar(bufnr)
      end
      if vim.wo[winid].winbar ~= next_wb then
        vim.wo[winid].winbar = next_wb
      end
    end

    local function refresh_all_winbars()
      for _, winid in ipairs(vim.api.nvim_list_wins()) do
        update_winbar(winid)
      end
    end

    _G.SequoiaBtnClick = function(id, _clicks, _btn, _mods)
      local fn = btn_actions[id]
      if not fn then
        return
      end
      local ok, err = pcall(fn)
      if not ok then
        vim.notify("Sequoia botón: " .. tostring(err), vim.log.levels.WARN)
      end
      refresh_all_winbars()
      vim.defer_fn(refresh_all_winbars, 300)
    end

    local function open_colab_picker()
      local items = {
        { label = "CPU           — Runtime estándar (gratis)", accel = "CPU", cmd = "ColabNew CPU" },
        { label = "GPU T4        — NVIDIA T4 15 GB", accel = "T4", cmd = "ColabNew --gpu T4" },
        { label = "GPU L4        — NVIDIA L4 24 GB (Pro)", accel = "L4", cmd = "ColabNew --gpu L4" },
        { label = "GPU G4        — NVIDIA RTX Pro / G4 (Pro)", accel = "G4", cmd = "ColabNew --gpu G4" },
        { label = "GPU A100      — NVIDIA A100 40/80 GB (Pro)", accel = "A100", cmd = "ColabNew --gpu A100" },
        { label = "GPU H100      — NVIDIA H100 80 GB (Pro)", accel = "H100", cmd = "ColabNew --gpu H100" },
        { label = "TPU v5e1      — Tensor Processing Unit v5e1", accel = "v5e1", cmd = "ColabNew --tpu v5e1" },
        { label = "TPU v6e1      — Tensor Processing Unit v6e1", accel = "v6e1", cmd = "ColabNew --tpu v6e1" },
        { label = "Listar sesiones activas (:ColabList)", accel = nil, cmd = "ColabList" },
        { label = "Iniciar sesión OAuth (:ColabLogin)", accel = nil, cmd = "ColabLogin" },
      }
      vim.ui.select(items, {
        prompt = "Google Colab · Elegir acelerador",
        format_item = function(it)
          return it.label
        end,
      }, function(choice)
        if not choice then
          return
        end
        if choice.accel then
          colab_selected_accel = choice.accel
          colab_connecting = true
          colab_connect_deadline = uv.now() + 25000
          refresh_all_winbars()
        end
        local ok, err = pcall(vim.cmd, choice.cmd)
        if not ok then
          colab_connecting = false
          vim.notify("Colab: " .. tostring(err), vim.log.levels.WARN)
        end
        refresh_all_winbars()
        vim.defer_fn(refresh_all_winbars, 400)
      end)
    end

    local function open_menu()
      local items = {
        { label = "[Colab]     Elegir GPU / TPU / CPU         (:ColabPicker)", fn = open_colab_picker },
        { label = "[Colab]     Iniciar sesión OAuth           (:ColabLogin)", fn = run_cmd("ColabLogin") },
        { label = "[Colab]     Nuevo runtime GPU T4           (<leader>Cg)", fn = run_cmd("ColabNew --gpu T4") },
        { label = "[Colab]     Nuevo runtime GPU L4           (<leader>CL)", fn = run_cmd("ColabNew --gpu L4") },
        { label = "[Colab]     Nuevo runtime CPU              (<leader>Cn)", fn = run_cmd("ColabNew") },
        { label = "[Colab]     Evaluar línea (Molten)         (<leader>Cl)", fn = run_cmd("MoltenEvaluateLine") },
        { label = "[Colab]     Mostrar salida (Molten)        (<leader>Co)", fn = run_cmd("MoltenShowOutput") },
        { label = "[Colab]     Ocultar salida (Molten)        (<leader>Ch)", fn = run_cmd("MoltenHideOutput") },
        { label = "[Colab]     Apagar GPU (Stop)              (<leader>Cs)", fn = run_cmd("ColabStop") },
        { label = "[Colab]     Listar sesiones activas        (<leader>Ca)", fn = run_cmd("ColabList") },
        { label = "[Live]      Toggle panel                   (<leader>ml)", fn = run_cmd("SequoiaLiveToggle") },
        { label = "[Live]      Ejecutar archivo               (<leader>mr)", fn = run_cmd("SequoiaLiveRun") },
        { label = "[Live]      Ejecutar celda #%%             (<leader>mc)", fn = run_cmd("SequoiaLiveCell") },
        { label = "[Live]      Auto-Run al guardar            (<leader>mw)", fn = run_cmd("SequoiaLiveWatch") },
        { label = "[Live]      Toggle inline MD/LaTeX         (<leader>mi)", fn = run_cmd("SequoiaInlineToggle") },
        { label = "[Live]      Flowchart C en vivo            (<leader>mf)", fn = run_cmd("SequoiaLiveFlowchart") },
        { label = "[Live]      Reset worker Python            (<leader>mx)", fn = run_cmd("SequoiaLiveReset") },
        { label = "[Kandly]    Apple Pencil -> LaTeX          (<leader>kl)", fn = run_cmd("KandlyLatex") },
        { label = "[Kandly]    Apple Pencil -> TikZ           (<leader>kt)", fn = run_cmd("KandlyTikz") },
        { label = "[Kandly]    Apple Pencil -> SVG            (<leader>ks)", fn = run_cmd("KandlySvg") },
        { label = "[Docs]      Abrir PDF hermano              (Skim/Sioyek)", fn = open_sibling_pdf },
        { label = "[Docs]      Recargar tema Pywal            (:WalReload)", fn = run_cmd("WalReload") },
        { label = "[Notebook]  Enviar archivo a NotebookLM    (TUI)", fn = function() open_notebooklm(true) end },
        { label = "[Notebook]  Abrir NotebookLM TUI           (Alt+N)", fn = function() open_notebooklm(false) end },
        { label = "[UI]        Mostrar/ocultar botones        (:SequoiaButtonsToggle)", fn = run_cmd("SequoiaButtonsToggle") },
      }
      vim.ui.select(items, {
        prompt = "Sequoia · Acciones",
        format_item = function(it)
          return it.label
        end,
      }, function(choice)
        if choice and choice.fn then
          local ok, err = pcall(choice.fn)
          if not ok then
            vim.notify("Sequoia: " .. tostring(err), vim.log.levels.WARN)
          end
          refresh_all_winbars()
        end
      end)
    end

    vim.api.nvim_create_user_command("ColabPicker", open_colab_picker, {
      desc = "Google Colab: Selector de CPU / GPU / TPU",
    })

    vim.api.nvim_create_user_command("SequoiaMenu", open_menu, {
      desc = "Sequoia: Menú de acciones (Colab, Live, Kandly, NotebookLM)",
    })

    vim.api.nvim_create_user_command("SequoiaButtonsToggle", function()
      enabled = not enabled
      refresh_all_winbars()
      vim.notify(
        enabled and "Sequoia: barra de botones activada" or "Sequoia: barra de botones oculta",
        vim.log.levels.INFO
      )
    end, { desc = "Sequoia: Mostrar/ocultar barra superior de botones" })

    vim.keymap.set("n", "<leader>.", "<cmd>SequoiaMenu<cr>", { desc = "Sequoia: Menú de acciones" })
    vim.keymap.set("n", "<F2>", "<cmd>SequoiaMenu<cr>", { desc = "Sequoia: Menú de acciones" })

    local grp = vim.api.nvim_create_augroup("SequoiaButtons", { clear = true })
    vim.api.nvim_create_autocmd("ColorScheme", {
      group = grp,
      callback = function()
        apply_highlights()
        refresh_all_winbars()
      end,
    })
    vim.api.nvim_create_autocmd({ "BufEnter", "FileType", "BufModifiedSet", "BufWritePost", "WinEnter" }, {
      group = grp,
      callback = function(ev)
        vim.schedule(function()
          update_winbar(vim.api.nvim_get_current_win())
          if ev.buf and vim.api.nvim_buf_is_valid(ev.buf) then
            for _, w in ipairs(vim.fn.win_findbuf(ev.buf)) do
              update_winbar(w)
            end
          end
        end)
      end,
    })

    -- Lightweight polling so async Colab/Live state changes light up automatically
    if uv and uv.new_timer then
      local timer = uv.new_timer()
      if timer then
        timer:start(1200, 1200, vim.schedule_wrap(function()
          if enabled then
            refresh_all_winbars()
          end
        end))
        vim.api.nvim_create_autocmd("VimLeavePre", {
          group = grp,
          callback = function()
            pcall(function()
              timer:stop()
              timer:close()
            end)
          end,
        })
      end
    end

    apply_highlights()
    update_winbar(vim.api.nvim_get_current_win())
  end)
end

return {}
