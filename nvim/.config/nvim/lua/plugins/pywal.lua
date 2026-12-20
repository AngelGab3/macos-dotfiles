local function apply_pywal()
  local wal_vim = vim.fn.expand("~/.cache/wal/colors-wal.vim")
  if vim.fn.filereadable(wal_vim) == 1 then
    local ok, pywal = pcall(require, "pywal")
    if ok then
      pywal.setup()
      vim.g.colors_name = "pywal"
      local groups = {
        "Normal",
        "NormalFloat",
        "NormalNC",
        "SignColumn",
        "NeoTreeNormal",
        "NeoTreeNormalNC",
      }
      for _, group in ipairs(groups) do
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
