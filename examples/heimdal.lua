-- heimdal.lua: a programmable alternative to heimdal.yaml. Use one or the other.
-- It returns the same structure, with the same names. Check it with:
--   heimdal validate

local mac = heimdal.os == "macos"
local work = heimdal.hostname:match("^corp%-") ~= nil

-- Ordinary Lua: build lists however you like.
local tools = { "git", "ripgrep", "fzf", mac and "mas" }
if work then
  table.insert(tools, "awscli")
end

return {
  heimdal = { version = "1" },

  packages = {
    common = tools, -- false entries, like "mas" on Linux, are skipped
  },

  profiles = {
    default = {
      -- Everything in .config, without listing each folder.
      dotfiles = heimdal.glob(".config/*"),
      templates = {
        {
          src = ".gitconfig.tmpl",
          dest = "~/.gitconfig",
          vars = { email = work and "me@corp.example" or "me@example.com" },
        },
      },
      hooks = {
        post_apply = {
          mac and "killall Dock",
          -- A function can decide for itself. run.sh stops the hook on failure.
          function(run)
            if run.changed(".config/nvim") then
              run.sh("nvim --headless '+Lazy! sync' +qa")
            end
          end,
        },
      },
    },
  },
}
