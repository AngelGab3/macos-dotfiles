return {
  dir = vim.fn.stdpath("config"),
  name = "kandly-pencil-bridge",
  lazy = false,
  config = function()
    local ns = vim.api.nvim_create_namespace("kandly_pencil_bridge")

    local function request_ipad_capture(fmt)
      local bin = vim.fn.expand("~/.local/bin/kandly-pencil")
      if vim.fn.executable(bin) ~= 1 then
        vim.notify("Kandly: no se encontró " .. bin, vim.log.levels.ERROR)
        return
      end

      local bufnr = vim.api.nvim_get_current_buf()
      local cursor = vim.api.nvim_win_get_cursor(0)
      local row = cursor[1] - 1
      local col = cursor[2]

      local mark_id = vim.api.nvim_buf_set_extmark(bufnr, ns, row, col, {
        virt_text = { { " [⏳ Esperando Apple Pencil en iPad (" .. fmt .. ")…]", "Comment" } },
        virt_text_pos = "inline",
        right_gravity = true,
      })

      local stdout_chunks = {}
      local stderr_chunks = {}

      vim.fn.jobstart({ bin, "--format", fmt, "--target", "stdout" }, {
        stdout_buffered = true,
        stderr_buffered = true,
        on_stdout = function(_, data)
          if data then
            stdout_chunks = data
          end
        end,
        on_stderr = function(_, data)
          if data then
            stderr_chunks = data
          end
        end,
        on_exit = function(_, code)
          vim.schedule(function()
            local pos = nil
            if vim.api.nvim_buf_is_valid(bufnr) then
              pos = vim.api.nvim_buf_get_extmark_by_id(bufnr, ns, mark_id, {})
              pcall(vim.api.nvim_buf_del_extmark, bufnr, ns, mark_id)
            end

            if code ~= 0 then
              local err_text = vim.trim(table.concat(stderr_chunks or {}, "\n"))
              if err_text == "" then
                err_text = "Captura cancelada o fallida (código " .. tostring(code) .. ")"
              end
              local level = code == 2 and vim.log.levels.INFO or vim.log.levels.WARN
              vim.notify("Kandly: " .. err_text, level)
              return
            end

            local lines = stdout_chunks or {}
            while #lines > 0 and lines[#lines] == "" do
              table.remove(lines)
            end
            if #lines == 0 then
              vim.notify("Kandly: respuesta vacía del iPad", vim.log.levels.WARN)
              return
            end

            if vim.api.nvim_buf_is_valid(bufnr) and vim.api.nvim_buf_is_loaded(bufnr) and pos and #pos == 2 then
              local erow, ecol = pos[1], pos[2]
              local ok = pcall(vim.api.nvim_buf_set_text, bufnr, erow, ecol, erow, ecol, lines)
              if ok then
                vim.notify("Kandly: insertado (" .. fmt .. ") y copiado al portapapeles", vim.log.levels.INFO)
                return
              end
            end
            vim.notify("Kandly: copiado al portapapeles (" .. fmt .. ")", vim.log.levels.INFO)
          end)
        end,
      })
    end

    vim.api.nvim_create_user_command("KandlyLatex", function()
      request_ipad_capture("latex")
    end, { desc = "Capturar ecuación LaTeX desde iPad (Kandly)" })

    vim.api.nvim_create_user_command("KandlyTikz", function()
      request_ipad_capture("tikz")
    end, { desc = "Capturar diagrama TikZ desde iPad (Kandly)" })

    vim.api.nvim_create_user_command("KandlySvg", function()
      request_ipad_capture("svg")
    end, { desc = "Capturar trazo SVG desde iPad (Kandly)" })

    vim.keymap.set("n", "<leader>kl", "<cmd>KandlyLatex<cr>", { desc = "Kandly: Apple Pencil -> LaTeX" })
    vim.keymap.set("n", "<leader>kt", "<cmd>KandlyTikz<cr>", { desc = "Kandly: Apple Pencil -> TikZ" })
    vim.keymap.set("n", "<leader>ks", "<cmd>KandlySvg<cr>", { desc = "Kandly: Apple Pencil -> SVG" })
  end,
}
