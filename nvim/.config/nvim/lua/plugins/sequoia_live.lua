return {
  dir = vim.fn.stdpath("config"),
  name = "sequoia-live",
  lazy = false,
  config = function()
    local uv = vim.uv or vim.loop
    local ns = vim.api.nvim_create_namespace("sequoia_live_inline")

    -- ── State ───────────────────────────────────────────────────────────────
    local state = {
      inline_enabled = true,
      sock_path = string.format("/tmp/sequoia_live_nvim_%d.sock", vim.fn.getpid()),
      kitty_win_id = nil,
      nvim_win_id = nil,
      nvim_buf_id = nil,
      nvim_job_id = nil,
      launching = false,
      user_closed = false,
      pending_payload = nil,
      retry_timer = nil,
      debounce_timer = nil,
      cursor_timer = nil,
      last_cursor_key = "",
      inline_timer = nil,
      watch_enabled = false,
      cfg_live = false,
    }

    -- ── Highlight Groups (Sequoia Monochrome Light) ─────────────────────────
    local function setup_highlights()
      local hl = vim.api.nvim_set_hl
      hl(0, "SequoiaMdH1", { bold = true, fg = "#282930" })
      hl(0, "SequoiaMdH2", { bold = true, fg = "#2b5b84" })
      hl(0, "SequoiaMdH3", { bold = true, fg = "#454752" })
      hl(0, "SequoiaMdMath", { italic = true, fg = "#2b5b84" })
      hl(0, "SequoiaMdCheckDone", { fg = "#1e6f49", bold = true })
      hl(0, "SequoiaMdCheckTodo", { fg = "#2b5b84", bold = true })
      hl(0, "SequoiaMdQuote", { fg = "#8b8f9c" })
      hl(0, "SequoiaMdRule", { fg = "#c9cbd6" })
      hl(0, "SequoiaMdBullet", { fg = "#2b5b84", bold = true })
    end
    setup_highlights()

    -- ── Phase 1A: Cursor-aware Inline Markdown / LaTeX Concealer ────────────
    local TEX_GLYPHS = {
      ["\\Leftrightarrow"] = "⇔",
      ["\\leftrightarrow"] = "↔",
      ["\\Rightarrow"] = "⇒",
      ["\\rightarrow"] = "→",
      ["\\leftarrow"] = "←",
      ["\\subseteq"] = "⊆",
      ["\\subset"] = "⊂",
      ["\\approx"] = "≈",
      ["\\forall"] = "∀",
      ["\\exists"] = "∃",
      ["\\partial"] = "∂",
      ["\\lambda"] = "λ",
      ["\\Lambda"] = "Λ",
      ["\\infty"] = "∞",
      ["\\nabla"] = "∇",
      ["\\notin"] = "∉",
      ["\\equiv"] = "≡",
      ["\\times"] = "×",
      ["\\alpha"] = "α",
      ["\\gamma"] = "γ",
      ["\\Gamma"] = "Γ",
      ["\\delta"] = "δ",
      ["\\Delta"] = "Δ",
      ["\\theta"] = "θ",
      ["\\sigma"] = "σ",
      ["\\Sigma"] = "Σ",
      ["\\omega"] = "ω",
      ["\\Omega"] = "Ω",
      ["\\beta"] = "β",
      ["\\sqrt"] = "√",
      ["\\cdot"] = "·",
      ["\\prod"] = "∏",
      ["\\int"] = "∫",
      ["\\sum"] = "∑",
      ["\\leq"] = "≤",
      ["\\geq"] = "≥",
      ["\\neq"] = "≠",
      ["\\cup"] = "∪",
      ["\\cap"] = "∩",
      ["\\phi"] = "φ",
      ["\\psi"] = "ψ",
      ["\\rho"] = "ρ",
      ["\\tau"] = "τ",
      ["\\pi"] = "π",
      ["\\mu"] = "μ",
      ["\\pm"] = "±",
      ["\\le"] = "≤",
      ["\\ge"] = "≥",
      ["\\ne"] = "≠",
      ["\\in"] = "∈",
      ["\\to"] = "→",
      ["\\cong"] = "≅",
      ["\\hookrightarrow"] = "↪",
      ["\\mapsto"] = "↦",
      ["\\mid"] = "∣",
      ["\\oplus"] = "⊕",
      ["\\otimes"] = "⊗",
      ["\\circ"] = "∘",
      ["\\mathbb{R}"] = "ℝ",
      ["\\mathbb{N}"] = "ℕ",
      ["\\mathbb{Z}"] = "ℤ",
      ["\\mathbb{Q}"] = "ℚ",
      ["\\mathbb{C}"] = "ℂ",
      ["^2"] = "²",
      ["^3"] = "³",
      ["^n"] = "ⁿ",
      ["_0"] = "₀",
      ["_1"] = "₁",
      ["_2"] = "₂",
      ["_3"] = "₃",
      ["_4"] = "₄",
      ["_5"] = "₅",
      ["_6"] = "₆",
      ["_7"] = "₇",
      ["_8"] = "₈",
      ["_9"] = "₉",
      ["_n"] = "ₙ",
      ["_i"] = "ᵢ",
      ["_k"] = "ₖ",
    }

    local function is_inline_ft(bufnr)
      local ft = vim.bo[bufnr].filetype
      return ft == "markdown" or ft == "tex" or ft == "plaintex"
    end

    local function render_inline_viewport(bufnr)
      if not vim.api.nvim_buf_is_valid(bufnr) then
        return
      end
      vim.api.nvim_buf_clear_namespace(bufnr, ns, 0, -1)
      if not state.inline_enabled or not is_inline_ft(bufnr) then
        return
      end
      if vim.api.nvim_get_current_buf() ~= bufnr then
        return
      end

      local mode = vim.api.nvim_get_mode().mode
      if mode:sub(1, 1) == "v" or mode:sub(1, 1) == "V" then
        return
      end

      local w0 = math.max(1, vim.fn.line("w0"))
      local w1 = math.min(vim.api.nvim_buf_line_count(bufnr), vim.fn.line("w$"))
      local cursor_row = vim.api.nvim_win_get_cursor(0)[1]
      local lines = vim.api.nvim_buf_get_lines(bufnr, w0 - 1, w1, false)
      local ft = vim.bo[bufnr].filetype
      local win_w = math.max(20, vim.api.nvim_win_get_width(0) - 6)

      pcall(function()
        vim.wo.conceallevel = 2
      end)

      for idx, line in ipairs(lines) do
        local lnum = w0 + idx - 1
        local row0 = lnum - 1
        if lnum ~= cursor_row then
          if ft == "markdown" then
            -- Headings
            local hashes = line:match("^(#+)%s+")
            if hashes then
              local lvl = #hashes
              local hl = lvl == 1 and "SequoiaMdH1" or (lvl == 2 and "SequoiaMdH2" or "SequoiaMdH3")
              local icon = lvl == 1 and "◆ " or (lvl == 2 and "◇ " or "▸ ")
              vim.api.nvim_buf_set_extmark(bufnr, ns, row0, 0, {
                end_col = lvl + 1,
                conceal = icon:sub(1, 1) == " " and "" or "",
                virt_text = { { icon, hl } },
                virt_text_pos = "inline",
              })
              vim.api.nvim_buf_set_extmark(bufnr, ns, row0, lvl + 1, {
                end_col = #line,
                hl_group = hl,
              })
            elseif line:match("^%s*%-+%s*$") or line:match("^%s*%*%*%*+%s*$") then
              vim.api.nvim_buf_set_extmark(bufnr, ns, row0, 0, {
                end_col = #line,
                conceal = "",
                virt_text = { { string.rep("─", math.min(win_w, 48)), "SequoiaMdRule" } },
                virt_text_pos = "inline",
              })
            else
              -- Checkboxes & bullets
              local s_col, e_col, mark = line:find("^(%s*%-%s*%[[xX]%])%s")
              if s_col and mark then
                local lead = line:match("^(%s*)") or ""
                vim.api.nvim_buf_set_extmark(bufnr, ns, row0, #lead, {
                  end_col = e_col - 1,
                  conceal = "",
                  virt_text = { { "☑", "SequoiaMdCheckDone" } },
                  virt_text_pos = "inline",
                })
              else
                local s2, e2 = line:find("^%s*%-%s*%[ %]%s")
                if s2 then
                  local lead = line:match("^(%s*)") or ""
                  vim.api.nvim_buf_set_extmark(bufnr, ns, row0, #lead, {
                    end_col = e2 - 1,
                    conceal = "",
                    virt_text = { { "☐", "SequoiaMdCheckTodo" } },
                    virt_text_pos = "inline",
                  })
                else
                  local sb, eb = line:find("^%s*[%-%*]%s")
                  if sb then
                    local lead = line:match("^(%s*)") or ""
                    vim.api.nvim_buf_set_extmark(bufnr, ns, row0, #lead, {
                      end_col = eb - 1,
                      conceal = "",
                      virt_text = { { "•", "SequoiaMdBullet" } },
                      virt_text_pos = "inline",
                    })
                  end
                end
              end
              -- Blockquote bar
              local sq, eq = line:find("^>%s?")
              if sq then
                vim.api.nvim_buf_set_extmark(bufnr, ns, row0, 0, {
                  end_col = eq,
                  conceal = "",
                  virt_text = { { "│ ", "SequoiaMdQuote" } },
                  virt_text_pos = "inline",
                })
              end
            end
          end

          -- LaTeX math symbol conceal (only conceal _/^-scripts inside $...$ so course_notes stays intact!)
          local math_spans = {}
          local mscan = 1
          while mscan <= #line do
            local ds = line:find("$", mscan, true)
            if not ds then
              break
            end
            local de = line:find("$", ds + 1, true)
            if not de then
              break
            end
            table.insert(math_spans, { ds, de })
            mscan = de + 1
          end
          local function in_math_span(pos)
            for _, sp in ipairs(math_spans) do
              if pos >= sp[1] and pos <= sp[2] then
                return true
              end
            end
            return false
          end

          for cmd, glyph in pairs(TEX_GLYPHS) do
            local search_from = 1
            while true do
              local s, e = line:find(cmd, search_from, true)
              if not s then
                break
              end
              local next_ch = line:sub(e + 1, e + 1)
              local is_cmd = cmd:sub(1, 1) == "\\"
              local boundary_ok = (not is_cmd)
                or (cmd:sub(-1) == "}")
                or (next_ch == "" or not next_ch:match("[%a]"))
              local script_ok = is_cmd or in_math_span(s)
              if boundary_ok and script_ok then
                vim.api.nvim_buf_set_extmark(bufnr, ns, row0, s - 1, {
                  end_col = e,
                  conceal = glyph,
                  hl_group = "SequoiaMdMath",
                })
              end
              search_from = e + 1
            end
          end
        end
      end
    end

    local function schedule_inline(bufnr)
      if state.inline_timer then
        state.inline_timer:stop()
        state.inline_timer:close()
        state.inline_timer = nil
      end
      local t = uv.new_timer()
      state.inline_timer = t
      t:start(30, 0, vim.schedule_wrap(function()
        if state.inline_timer == t then
          state.inline_timer = nil
        end
        t:close()
        render_inline_viewport(bufnr)
      end))
    end

    -- ── Phase 1B / 2 / 3: Kitty Split + Unix Socket IPC ─────────────────────
    local function find_kitten()
      local app = "/Applications/kitty.app/Contents/MacOS/kitten"
      if vim.fn.executable(app) == 1 then
        return app
      end
      if vim.fn.executable("kitten") == 1 then
        return "kitten"
      end
      return nil
    end

    local function find_live_bin()
      local b = vim.fn.expand("~/Scripts/bin/sequoia-live")
      if vim.fn.executable(b) == 1 then
        return b
      end
      return nil
    end

    local function is_socket_ready()
      local st = uv.fs_stat(state.sock_path)
      return st ~= nil
    end

    local function write_to_socket(json_str, on_fail)
      local pipe = uv.new_pipe(false)
      pipe:connect(state.sock_path, function(err)
        if err then
          if not pipe:is_closing() then
            pipe:close()
          end
          if on_fail then
            on_fail(err)
          end
          return
        end
        pipe:write(json_str .. "\n", function()
          if not pipe:is_closing() then
            pipe:close()
          end
        end)
      end)
    end

    local function schedule_retry()
      if state.retry_timer then
        return
      end
      local attempts = 0
      local t = uv.new_timer()
      state.retry_timer = t
      t:start(120, 120, vim.schedule_wrap(function()
        attempts = attempts + 1
        if not state.pending_payload or attempts > 20 then
          if state.retry_timer == t then
            state.retry_timer = nil
          end
          t:stop()
          t:close()
          return
        end
        if is_socket_ready() then
          local encoded = state.pending_payload
          state.pending_payload = nil
          if state.retry_timer == t then
            state.retry_timer = nil
          end
          t:stop()
          t:close()
          write_to_socket(encoded)
        end
      end))
    end

    local function send_payload(tbl)
      local ok, encoded = pcall(vim.json.encode, tbl)
      if not ok then
        return
      end
      if not is_socket_ready() then
        state.pending_payload = encoded
        schedule_retry()
        return
      end
      write_to_socket(encoded, function()
        state.pending_payload = encoded
        vim.schedule(schedule_retry)
      end)
    end

    local function buf_content(bufnr)
      local lines = vim.api.nvim_buf_get_lines(bufnr, 0, -1, false)
      return table.concat(lines, "\n")
    end

    local function buf_meta(bufnr)
      local full = vim.api.nvim_buf_get_name(bufnr)
      local fname = full ~= "" and vim.fn.fnamemodify(full, ":t") or "buffer"
      local cwd = full ~= "" and vim.fn.fnamemodify(full, ":h") or vim.fn.getcwd()
      return fname, cwd
    end

    local function extract_current_cell(bufnr)
      local lines = vim.api.nvim_buf_get_lines(bufnr, 0, -1, false)
      local cur = vim.api.nvim_win_get_cursor(0)[1]
      local markers = {}
      for i, ln in ipairs(lines) do
        if ln:match("^%s*#%s*%%%%") then
          table.insert(markers, i)
        end
      end
      if #markers == 0 then
        return table.concat(lines, "\n")
      end
      local start_l = 1
      local end_l = #lines
      for _, m in ipairs(markers) do
        if m <= cur then
          start_l = m + 1
        elseif m > cur then
          end_l = m - 1
          break
        end
      end
      if start_l > end_l then
        return ""
      end
      return table.concat(vim.list_slice(lines, start_l, end_l), "\n")
    end

    local function is_pane_open()
      if state.launching then
        return true
      end
      if state.kitty_win_id ~= nil then
        return true
      end
      if state.nvim_win_id ~= nil and vim.api.nvim_win_is_valid(state.nvim_win_id) then
        return true
      end
      return false
    end

    local function open_nvim_split(bin, after_open)
      local orig_win = vim.api.nvim_get_current_win()
      vim.cmd("botright vnew")
      local win = vim.api.nvim_get_current_win()
      local buf = vim.api.nvim_get_current_buf()
      local target_w = math.max(36, math.floor(vim.o.columns * 0.46))
      pcall(vim.api.nvim_win_set_width, win, target_w)
      vim.bo[buf].buflisted = false
      vim.bo[buf].bufhidden = "wipe"
      vim.wo[win].number = false
      vim.wo[win].relativenumber = false
      vim.wo[win].signcolumn = "no"
      vim.wo[win].winfixwidth = true
      vim.wo[win].cursorline = false

      pcall(uv.fs_unlink, state.sock_path)
      local job = vim.fn.termopen({ bin, "--socket", state.sock_path }, {
        on_exit = function()
          vim.schedule(function()
            state.nvim_job_id = nil
            state.nvim_win_id = nil
            state.nvim_buf_id = nil
          end)
        end,
      })
      state.nvim_win_id = win
      state.nvim_buf_id = buf
      state.nvim_job_id = job

      if vim.api.nvim_win_is_valid(orig_win) then
        vim.api.nvim_set_current_win(orig_win)
      end
      if after_open then
        after_open()
      end
      return true
    end

    local function open_live_pane(after_open)
      if is_pane_open() then
        if after_open then
          after_open()
        end
        return true
      end
      local bin = find_live_bin()
      if not bin then
        vim.notify("Sequoia Live: no se encontró ~/Scripts/bin/sequoia-live.", vim.log.levels.ERROR)
        return false
      end

      -- Path A: native Kitty right-hand vsplit (full high-res PNG graphics) when KITTY_LISTEN_ON is active
      local listen_on = vim.env.KITTY_LISTEN_ON
      local kitten = find_kitten()
      state.launching = true
      if listen_on and listen_on ~= "" and kitten then
        pcall(uv.fs_unlink, state.sock_path)
        -- Force splits layout so --location=vsplit always opens to the RIGHT (never bottom!)
        vim.fn.system({ kitten, "@", "--to", listen_on, "goto-layout", "splits" })
        local res = vim.fn.systemlist({
          kitten,
          "@",
          "--to",
          listen_on,
          "launch",
          "--type=window",
          "--location=vsplit",
          "--bias=46",
          "--dont-take-focus",
          "--title",
          "SequoiaLive",
          bin,
          "--socket",
          state.sock_path,
        })
        if vim.v.shell_error == 0 then
          local win_id = vim.trim(res[#res] or "")
          state.kitty_win_id = win_id ~= "" and win_id or "active"
          state.launching = false
          if after_open then
            after_open()
          end
          return true
        end
      end

      -- Path B: instant right-hand Neovim terminal split fallback (works even before restarting Kitty)
      local ok = open_nvim_split(bin, after_open)
      state.launching = false
      return ok
    end

    local function close_live_pane()
      if is_socket_ready() then
        send_payload({ action = "quit" })
      end
      if state.kitty_win_id and state.kitty_win_id ~= "active" then
        local kitten = find_kitten()
        local listen_on = vim.env.KITTY_LISTEN_ON
        if kitten and listen_on and listen_on ~= "" then
          vim.fn.jobstart(
            { kitten, "@", "--to", listen_on, "close-window", "--match", "id:" .. state.kitty_win_id },
            { detach = true }
          )
        end
      end
      if state.nvim_win_id and vim.api.nvim_win_is_valid(state.nvim_win_id) then
        pcall(vim.api.nvim_win_close, state.nvim_win_id, true)
      end
      if state.nvim_buf_id and vim.api.nvim_buf_is_valid(state.nvim_buf_id) then
        pcall(vim.api.nvim_buf_delete, state.nvim_buf_id, { force = true })
      end
      state.kitty_win_id = nil
      state.nvim_win_id = nil
      state.nvim_buf_id = nil
      state.nvim_job_id = nil
      state.launching = false
      state.last_cursor_key = ""
      state.cfg_live = false
    end

    local function is_inside_md_link_url(text, byte_pos)
      local prefix = text:sub(1, byte_pos)
      local open_idx = prefix:match(".*()%]%(")
      if not open_idx then
        return false
      end
      local after_open = prefix:sub(open_idx + 2)
      return not after_open:find(")", 1, true)
    end

    local function cursor_info()
      local pos = vim.api.nvim_win_get_cursor(0)
      local line = pos[1]
      local col0 = pos[2]
      local text = vim.api.nvim_get_current_line() or ""
      local word = vim.fn.expand("<cword>") or ""
      local occ = 0
      if word ~= "" then
        local pat = "\\c\\<" .. vim.fn.escape(word, "\\") .. "\\>"
        local scan = 0
        local vis_occ = 0
        while scan <= #text do
          local m = vim.fn.matchstrpos(text, pat, scan)
          local m_start = m[2]
          local m_end = m[3]
          if m_start < 0 then
            break
          end
          if not is_inside_md_link_url(text, m_start) then
            if col0 >= m_start and col0 < m_end then
              occ = vis_occ
              break
            end
            vis_occ = vis_occ + 1
          end
          scan = math.max(m_end, m_start + 1)
        end
      end
      return line, word, occ
    end

    local function sync_doc_now(bufnr, force_compile)
      if not vim.api.nvim_buf_is_valid(bufnr) then
        return
      end
      local ft = vim.bo[bufnr].filetype
      local full = vim.api.nvim_buf_get_name(bufnr)
      local fname, _ = buf_meta(bufnr)
      local cursor_line, cursor_word, cursor_occ = cursor_info()
      state.last_cursor_key = tostring(cursor_line) .. ":" .. cursor_word .. ":" .. tostring(cursor_occ)
      if ft == "markdown" then
        send_payload({
          action = "md",
          content = buf_content(bufnr),
          filename = fname,
          cursor_line = cursor_line,
          cursor_word = cursor_word,
          cursor_occ = cursor_occ,
        })
      elseif ft == "tex" or ft == "plaintex" then
        if full ~= "" then
          send_payload({
            action = "tex_view",
            filepath = full,
            filename = fname,
            compile = force_compile == true,
            cursor_line = cursor_line,
          })
        end
      elseif ft == "c" and state.cfg_live then
        send_payload({
          action = "c_cfg",
          content = buf_content(bufnr),
          filename = fname,
        })
      end
    end

    local function schedule_cursor_sync(bufnr)
      if not is_pane_open() then
        return
      end
      local ft = vim.bo[bufnr].filetype
      if ft ~= "markdown" and ft ~= "tex" and ft ~= "plaintex" then
        return
      end
      if state.cursor_timer then
        state.cursor_timer:stop()
        state.cursor_timer:close()
        state.cursor_timer = nil
      end
      local delay = (ft == "markdown") and 80 or 180
      local t = uv.new_timer()
      state.cursor_timer = t
      t:start(delay, 0, vim.schedule_wrap(function()
        if state.cursor_timer == t then
          state.cursor_timer = nil
        end
        t:close()
        if not vim.api.nvim_buf_is_valid(bufnr) or vim.api.nvim_get_current_buf() ~= bufnr then
          return
        end
        if not is_pane_open() then
          return
        end
        if ft == "tex" or ft == "plaintex" then
          local full = vim.api.nvim_buf_get_name(bufnr)
          local line = vim.api.nvim_win_get_cursor(0)[1]
          local key = "tex:" .. tostring(line)
          if full == "" or key == state.last_cursor_key then
            return
          end
          state.last_cursor_key = key
          send_payload({
            action = "tex_sync",
            filepath = full,
            line = line,
          })
          return
        end
        local line, word, occ = cursor_info()
        local key = tostring(line) .. ":" .. word .. ":" .. tostring(occ)
        if key == state.last_cursor_key then
          return
        end
        state.last_cursor_key = key
        send_payload({
          action = "cursor",
          line = line,
          word = word,
          occ = occ,
        })
      end))
    end

    local function schedule_live_sync(bufnr, delay_ms)
      if not is_pane_open() and not state.kitty_win_id and not state.nvim_win_id then
        return
      end
      if state.debounce_timer then
        state.debounce_timer:stop()
        state.debounce_timer:close()
        state.debounce_timer = nil
      end
      local t = uv.new_timer()
      state.debounce_timer = t
      t:start(delay_ms or 200, 0, vim.schedule_wrap(function()
        if state.debounce_timer == t then
          state.debounce_timer = nil
        end
        t:close()
        sync_doc_now(bufnr)
      end))
    end

    local function run_buffer(cell_only)
      local bufnr = vim.api.nvim_get_current_buf()
      local ft = vim.bo[bufnr].filetype
      local fname, cwd = buf_meta(bufnr)
      if ft == "markdown" then
        open_live_pane(function()
          sync_doc_now(bufnr, false)
        end)
        return
      end
      if ft == "tex" or ft == "plaintex" then
        open_live_pane(function()
          sync_doc_now(bufnr, true)
        end)
        return
      end
      if ft == "python" then
        local code = cell_only and extract_current_cell(bufnr) or buf_content(bufnr)
        open_live_pane(function()
          send_payload({
            action = "py_run",
            content = code,
            filename = fname,
            cwd = cwd,
          })
        end)
        return
      end
      if ft == "c" then
        open_live_pane(function()
          send_payload({
            action = "c_run",
            content = buf_content(bufnr),
            filename = fname,
            cwd = cwd,
          })
        end)
        return
      end
      vim.notify("Sequoia Live: filetype no soportado (" .. ft .. ")", vim.log.levels.INFO)
    end

    -- ── Autocmds ────────────────────────────────────────────────────────────
    local group = vim.api.nvim_create_augroup("SequoiaLive", { clear = true })

    vim.api.nvim_create_autocmd({ "BufEnter", "CursorMoved", "CursorMovedI", "TextChanged", "TextChangedI", "WinScrolled" }, {
      group = group,
      callback = function(ev)
        if is_inline_ft(ev.buf) then
          schedule_inline(ev.buf)
        end
      end,
    })

    vim.api.nvim_create_autocmd({ "CursorMoved", "CursorMovedI" }, {
      group = group,
      callback = function(ev)
        if is_inline_ft(ev.buf) and is_pane_open() then
          schedule_cursor_sync(ev.buf)
        end
      end,
    })

    vim.api.nvim_create_autocmd({ "BufEnter", "FileType" }, {
      group = group,
      callback = function(ev)
        if not is_inline_ft(ev.buf) then
          return
        end
        if #vim.api.nvim_list_uis() > 0 and vim.o.columns >= 96 and not state.user_closed and not is_pane_open() then
          local target_buf = ev.buf
          vim.schedule(function()
            if vim.api.nvim_buf_is_valid(target_buf) and not state.user_closed and not is_pane_open() then
              open_live_pane(function()
                sync_doc_now(target_buf)
              end)
            end
          end)
        end
      end,
    })

    vim.api.nvim_create_autocmd({ "BufEnter", "TextChanged", "TextChangedI", "BufWritePost" }, {
      group = group,
      callback = function(ev)
        if not is_pane_open() and not state.kitty_win_id and not state.nvim_win_id then
          return
        end
        local ft = vim.bo[ev.buf].filetype
        if ft == "markdown" then
          schedule_live_sync(ev.buf, 200)
        elseif ft == "tex" or ft == "plaintex" then
          if ev.event == "BufWritePost" then
            sync_doc_now(ev.buf, true)
          elseif ev.event == "BufEnter" then
            sync_doc_now(ev.buf, false)
          end
        elseif ft == "c" and state.cfg_live then
          schedule_live_sync(ev.buf, 250)
        end
      end,
    })

    vim.api.nvim_create_autocmd("BufWritePost", {
      group = group,
      callback = function(ev)
        if not state.watch_enabled or (not is_pane_open() and not state.kitty_win_id and not state.nvim_win_id) then
          return
        end
        local ft = vim.bo[ev.buf].filetype
        if ft == "python" or ft == "c" then
          run_buffer(false)
        end
      end,
    })

    vim.api.nvim_create_autocmd("VimLeavePre", {
      group = group,
      callback = function()
        close_live_pane()
      end,
    })

    -- ── Commands & Keymaps ──────────────────────────────────────────────────
    vim.api.nvim_create_user_command("SequoiaLiveToggle", function()
      if is_pane_open() then
        state.user_closed = true
        close_live_pane()
      else
        state.user_closed = false
        local bufnr = vim.api.nvim_get_current_buf()
        open_live_pane(function()
          sync_doc_now(bufnr)
        end)
      end
    end, { desc = "Abrir/cerrar panel Sequoia Live en Kitty" })

    vim.api.nvim_create_user_command("SequoiaLiveRun", function()
      run_buffer(false)
    end, { desc = "Ejecutar archivo actual en Sequoia Live" })

    vim.api.nvim_create_user_command("SequoiaLiveCell", function()
      run_buffer(true)
    end, { desc = "Ejecutar celda # %% actual en Sequoia Live" })

    vim.api.nvim_create_user_command("SequoiaLiveWatch", function()
      state.watch_enabled = not state.watch_enabled
      vim.notify(
        "Sequoia Live Auto-Run al guardar: " .. (state.watch_enabled and "ACTIVO" or "DESACTIVADO"),
        vim.log.levels.INFO
      )
    end, { desc = "Alternar Auto-Run al guardar para Python/C" })

    vim.api.nvim_create_user_command("SequoiaLiveFlowchart", function()
      local bufnr = vim.api.nvim_get_current_buf()
      if vim.bo[bufnr].filetype ~= "c" then
        vim.notify("Sequoia Live Flowchart solo aplica a archivos C.", vim.log.levels.INFO)
        return
      end
      state.cfg_live = not state.cfg_live
      open_live_pane(function()
        local fname, _ = buf_meta(bufnr)
        send_payload({
          action = "c_cfg",
          content = buf_content(bufnr),
          filename = fname,
        })
      end)
    end, { desc = "Diagrama de flujo (CFG) en vivo de archivo C" })

    vim.api.nvim_create_user_command("SequoiaInlineToggle", function()
      state.inline_enabled = not state.inline_enabled
      render_inline_viewport(vim.api.nvim_get_current_buf())
      vim.notify(
        "Sequoia Inline MD/LaTeX: " .. (state.inline_enabled and "ON" or "OFF"),
        vim.log.levels.INFO
      )
    end, { desc = "Alternar renderizado inline Markdown/LaTeX" })

    vim.api.nvim_create_user_command("SequoiaLiveReset", function()
      send_payload({ action = "py_reset" })
      vim.notify("Sequoia Live: worker de Python reiniciado.", vim.log.levels.INFO)
    end, { desc = "Reiniciar worker Python (libera RAM)" })

    vim.keymap.set("n", "<leader>ml", "<cmd>SequoiaLiveToggle<cr>", { desc = "Sequoia Live: Toggle panel" })
    vim.keymap.set("n", "<leader>mr", "<cmd>SequoiaLiveRun<cr>", { desc = "Sequoia Live: Ejecutar archivo" })
    vim.keymap.set("n", "<leader>mc", "<cmd>SequoiaLiveCell<cr>", { desc = "Sequoia Live: Ejecutar celda #%%" })
    vim.keymap.set("n", "<leader>mw", "<cmd>SequoiaLiveWatch<cr>", { desc = "Sequoia Live: Auto-Run al guardar" })
    vim.keymap.set("n", "<leader>mf", "<cmd>SequoiaLiveFlowchart<cr>", { desc = "Sequoia Live: Flowchart C en vivo" })
    vim.keymap.set("n", "<leader>mi", "<cmd>SequoiaInlineToggle<cr>", { desc = "Sequoia Live: Toggle inline MD/LaTeX" })
    vim.keymap.set("n", "<leader>mn", function()
      send_payload({ action = "img_nav", delta = 1 })
    end, { desc = "Sequoia Live: Siguiente figura" })
    vim.keymap.set("n", "<leader>mp", function()
      send_payload({ action = "img_nav", delta = -1 })
    end, { desc = "Sequoia Live: Figura anterior" })
    vim.keymap.set("n", "<leader>mj", function()
      send_payload({ action = "scroll", delta = 6 })
    end, { desc = "Sequoia Live: Scroll abajo" })
    vim.keymap.set("n", "<leader>mk", function()
      send_payload({ action = "scroll", delta = -6 })
    end, { desc = "Sequoia Live: Scroll arriba" })
    vim.keymap.set("n", "<leader>mx", "<cmd>SequoiaLiveReset<cr>", { desc = "Sequoia Live: Reset worker Python" })

    _G.SequoiaLiveStatus = function()
      local panel_open = (state.kitty_win_id ~= nil)
        or (state.nvim_win_id ~= nil and vim.api.nvim_win_is_valid(state.nvim_win_id))
      return {
        panel_open = panel_open,
        inline_enabled = state.inline_enabled == true,
        watch_enabled = state.watch_enabled == true,
        cfg_live = state.cfg_live == true,
      }
    end
  end,
}
