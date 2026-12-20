local function is_light_hex(hex)
  if type(hex) ~= "string" then
    return false
  end
  local r, g, b = hex:match("^#?(%x%x)(%x%x)(%x%x)$")
  if not r then
    return false
  end
  local lum = (0.299 * tonumber(r, 16) + 0.587 * tonumber(g, 16) + 0.114 * tonumber(b, 16)) / 255
  return lum > 0.5
end

local function apply_pywal()
  local wal_vim = vim.fn.expand("~/.cache/wal/colors-wal.vim")
  if vim.fn.filereadable(wal_vim) == 1 then
    pcall(vim.cmd, "source " .. vim.fn.fnameescape(wal_vim))
    local light = is_light_hex(vim.g.background)
    vim.o.background = light and "light" or "dark"

    local ok, pywal = pcall(require, "pywal")
    if ok then
      pywal.setup()
      vim.o.background = light and "light" or "dark"
      vim.g.colors_name = "pywal"

      if light then
        local light_overrides = {
          Visual = { bg = "#d5d5df", fg = "#282930" },
          Search = { bg = "#d5d5df", fg = "#282930", bold = true },
          IncSearch = { bg = "#525666", fg = "#edeef2", bold = true },
          CursorLine = { bg = "#e3e4eb" },
          LineNr = { fg = "#8b8f9c", bg = "none" },
          CursorLineNr = { fg = "#282930", bold = true, bg = "none" },
          Comment = { fg = "#7a7e8c", italic = true },
          FloatBorder = { fg = "#5f6370", bg = "none" },
          StatusLine = { fg = "#282930", bg = "#d4d5dc" },
          StatusLineNC = { fg = "#5f6370", bg = "#e3e4eb" },
          Pmenu = { fg = "#282930", bg = "#e3e4eb" },
          PmenuSel = { fg = "#edeef2", bg = "#525666", bold = true },
        }
        for group, opts in pairs(light_overrides) do
          vim.api.nvim_set_hl(0, group, opts)
        end
      end

      local transparent_groups = {
        "Normal",
        "NormalFloat",
        "NormalNC",
        "SignColumn",
        "NeoTreeNormal",
        "NeoTreeNormalNC",
      }
      for _, group in ipairs(transparent_groups) do
        vim.api.nvim_set_hl(0, group, { bg = "none" })
      end
      return
    end
  end
  pcall(vim.cmd, "colorscheme tokyonight")
end

return {
  {
    "AlphaTechnolog/pywal.nvim",
    name = "pywal",
    lazy = false,
    priority = 1000,
    config = function()
      apply_pywal()

      vim.api.nvim_create_user_command("WalReload", apply_pywal, {
        desc = "Reload Pywal16 colorscheme",
      })

      vim.api.nvim_create_autocmd("Signal", {
        pattern = "SIGUSR1",
        callback = function()
          vim.schedule(apply_pywal)
        end,
      })
    end,
  },
  {
    "LazyVim/LazyVim",
    opts = {
      colorscheme = apply_pywal,
    },
  },
}
