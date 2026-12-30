return {
  "epwalsh/obsidian.nvim",
  version = "*",
  lazy = true,
  ft = "markdown",
  dependencies = {
    "nvim-lua/plenary.nvim",
  },
  opts = {
    workspaces = {
      {
        name = "personal",
        path = "~/Notes",
      },
      {
        name = "kandly",
        path = "~/Documents/My_notes/vault",
      },
    },
    daily_notes = {
      folder = "diario",
      date_format = "%Y-%m-%d",
      template = "diario.md",
    },
    templates = {
      folder = "templates",
      date_format = "%Y-%m-%d",
      time_format = "%H:%M",
    },
    -- LazyVim uses blink.cmp instead of nvim-cmp
    completion = {
      nvim_cmp = false,
      min_chars = 2,
    },
    -- Avoid conflicts with LazyVim's markdown rendering
    ui = {
      enable = false,
    },
    note_id_func = function(title)
      if title ~= nil then
        return title:gsub(" ", "-"):gsub("[^A-Za-z0-9-]", ""):lower()
      end
      local suffix = ""
      for _ = 1, 4 do
        suffix = suffix .. string.char(math.random(65, 90))
      end
      return suffix
    end,
    mappings = {
      ["gf"] = {
        action = function()
          return require("obsidian").util.gf_passthrough()
        end,
        opts = { noremap = false, expr = true, buffer = true },
      },
      ["<leader>ch"] = {
        action = function()
          return require("obsidian").util.toggle_checkbox()
        end,
        opts = { buffer = true },
      },
      ["<leader>kp"] = {
        action = function()
          local md_path = vim.api.nvim_buf_get_name(0)
          if md_path == "" then
            vim.notify("Kandly: buffer sin archivo", vim.log.levels.WARN)
            return
          end
          local pdf_path = md_path:gsub("%.md$", ".pdf")
          if vim.fn.filereadable(pdf_path) == 0 then
            local dir = vim.fn.fnamemodify(md_path, ":h")
            local lines = vim.api.nvim_buf_get_lines(0, 0, 30, false)
            for _, line in ipairs(lines) do
              local ref = line:match('pdf:%s*"?%[%[([^%]]+%.pdf)%]%]"?')
              if ref then
                local cand = dir .. "/" .. ref
                if vim.fn.filereadable(cand) == 1 then
                  pdf_path = cand
                  break
                end
              end
            end
          end
          if vim.fn.filereadable(pdf_path) == 1 then
            vim.fn.jobstart({ "open", "-a", "Skim", pdf_path }, { detach = true })
          else
            vim.notify("Kandly: no se encontró PDF hermano para esta nota", vim.log.levels.WARN)
          end
        end,
        opts = { buffer = true, desc = "Abrir PDF hermano en Skim (Kandly)" },
      },
    },
  },
}
