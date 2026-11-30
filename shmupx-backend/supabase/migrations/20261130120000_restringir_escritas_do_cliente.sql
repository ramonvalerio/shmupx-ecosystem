drop policy if exists perfis_jogadores_update_proprio on public.perfis_jogadores;
revoke insert, update, delete on public.perfis_jogadores from anon, authenticated;

revoke all on function public.buscar_conhecimento_robotx(uuid, extensions.vector, integer) from public, anon, authenticated;
grant execute on function public.buscar_conhecimento_robotx(uuid, extensions.vector, integer) to service_role;
