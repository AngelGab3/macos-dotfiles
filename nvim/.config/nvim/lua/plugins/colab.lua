-- Google Colab + Molten + Jupytext + image.nvim (Kitty)
-- Uses isolated uv venv at ~/.local/share/nvim/colab-venv so Miniconda base stays clean.
local colab_py = vim.fn.expand("~/.local/share/nvim/colab-venv/bin/python")
if vim.fn.executable(colab_py) == 1 then
  vim.g.python3_host_prog = colab_py
end

return {
  {
    "3rd/image.nvim",
    lazy = true,
    opts = {
      backend = "kitty",
      processor = "magick_cli",
      max_width = 100,
      max_height = 14,
      max_height_window_percentage = math.huge,
      max_width_window_percentage = math.huge,
      window_overlap_clear_enabled = true,
      hijack_file_patterns = {},
    },
  },
  {
    "goerz/jupytext.nvim",
    opts = {
      format = "py:percent",
    },
  },
  {
    "benlubas/molten-nvim",
    version = "^1.0.0",
    build = ":UpdateRemotePlugins",
    dependencies = { "3rd/image.nvim" },
    init = function()
      vim.g.molten_image_provider = "image.nvim"
      vim.g.molten_output_win_max_height = 18
      vim.g.molten_auto_open_output = false
      vim.g.molten_virt_text_output = true
      vim.g.molten_virt_lines_off_by_1 = true
    end,
    keys = {
      { "<leader>Ci", "<cmd>MoltenInit<cr>", desc = "Molten: Init kernel" },
      { "<leader>Cl", "<cmd>MoltenEvaluateLine<cr>", desc = "Molten: Eval line" },
      { "<leader>Cv", ":<C-u>MoltenEvaluateVisual<cr>gv", mode = "v", desc = "Molten: Eval visual" },
      { "<leader>Cc", "<cmd>MoltenReevaluateCell<cr>", desc = "Molten: Re-eval cell" },
      { "<leader>Cd", "<cmd>MoltenDelete<cr>", desc = "Molten: Delete cell output" },
      { "<leader>Co", "<cmd>MoltenShowOutput<cr>", desc = "Molten: Show output" },
      { "<leader>Ch", "<cmd>MoltenHideOutput<cr>", desc = "Molten: Hide output" },
    },
  },
  {
    "wisteriahuman/colab.nvim",
    lazy = false,
    build = "uv sync",
    dependencies = { "benlubas/molten-nvim" },
    opts = {},
    keys = {
      { "<leader>Cn", "<cmd>ColabNew<cr>", desc = "Colab: New CPU runtime" },
      { "<leader>Cg", "<cmd>ColabNew --gpu T4<cr>", desc = "Colab: New T4 GPU runtime" },
      { "<leader>CL", "<cmd>ColabNew --gpu L4<cr>", desc = "Colab: New L4 GPU runtime" },
      { "<leader>Cs", "<cmd>ColabStop<cr>", desc = "Colab: Stop runtime" },
      { "<leader>Ca", "<cmd>ColabList<cr>", desc = "Colab: List active runtimes" },
    },
  },
}
