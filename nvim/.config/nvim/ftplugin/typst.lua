-- Exclusive mapping for Typst buffers (.typ files)
vim.keymap.set("n", "<leader>t", function()
  local pdf_path = vim.fn.expand("%:p:r") .. ".pdf"

  if vim.fn.filereadable(pdf_path) == 1 then
    if vim.fn.executable("sioyek") == 1 then
      vim.fn.jobstart({ "sioyek", pdf_path }, { detach = true })
      print("PDF Preview: sioyek -> " .. vim.fn.expand("%:t:r") .. ".pdf")
    elseif vim.fn.isdirectory("/Applications/Skim.app") == 1 then
      vim.fn.jobstart({ "open", "-a", "Skim", pdf_path }, { detach = true })
      print("PDF Preview: Skim -> " .. vim.fn.expand("%:t:r") .. ".pdf")
    else
      vim.fn.jobstart({ "open", pdf_path }, { detach = true })
      print("PDF Preview: open -> " .. vim.fn.expand("%:t:r") .. ".pdf")
    end
  else
    print("PDF no encontrado. Guarda el archivo (.typ) para que Tinymist lo compile.")
  end
end, { buffer = true, desc = "Open compiled Typst PDF", silent = true })
